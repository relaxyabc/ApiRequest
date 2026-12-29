use crate::net::PreparedRequest;
use std::net::ToSocketAddrs;
use tungstenite::client::IntoClientRequest;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub enum WsEvent {
    Connected(u16, Vec<(String, String)>),
    In(String),
    Out(String),
    Error(String),
    Closed,
}

pub type Outbox = Arc<Mutex<Vec<String>>>;

fn set_nonblocking(stream: &mut tungstenite::stream::MaybeTlsStream<std::net::TcpStream>) -> std::io::Result<()> {
    use tungstenite::stream::MaybeTlsStream;
    match stream {
        MaybeTlsStream::Plain(s) => s.set_nonblocking(true),
        MaybeTlsStream::Rustls(s) => s.sock.set_nonblocking(true),
        _ => Ok(()),
    }
}

/// Connect, then pump messages until `cancel` is set. Outgoing text is drained from `outbox`.
pub fn run(prep: PreparedRequest, cancel: Arc<AtomicBool>, outbox: Outbox, mut on_event: impl FnMut(WsEvent) + Send + 'static) {
    let _ = run_inner(prep, &cancel, &outbox, &mut on_event);
}

fn run_inner(prep: PreparedRequest, cancel: &AtomicBool, outbox: &Outbox, on_event: &mut impl FnMut(WsEvent)) -> anyhow::Result<()> {
    let mut request = prep.url.into_client_request().map_err(|e| anyhow::anyhow!("WebSocket URL 无效: {}", e))?;
    for (k, v) in &prep.headers {
        request.headers_mut().insert(
            tungstenite::http::header::HeaderName::from_bytes(k.as_bytes())?,
            tungstenite::http::header::HeaderValue::from_str(v)?,
        );
    }
    let uri = request.uri().clone();
    let host = uri.host().ok_or_else(|| anyhow::anyhow!("URL 缺少主机名"))?.trim_start_matches('[').trim_end_matches(']').to_string();
    let tls = matches!(uri.scheme_str(), Some("wss") | Some("https"));
    let port = uri.port_u16().unwrap_or(if tls { 443 } else { 80 });
    let mut addrs: Vec<std::net::SocketAddr> = (host.as_str(), port).to_socket_addrs()?.collect();
    addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
    let mut stream = None;
    let mut last_err = None;
    for addr in &addrs {
        match std::net::TcpStream::connect_timeout(addr, std::time::Duration::from_secs(4)) {
            Ok(s) => { stream = Some(s); break; }
            Err(e) => last_err = Some(e),
        }
    }
    let Some(stream) = stream else {
        on_event(WsEvent::Error(format!("连接失败: {}", last_err.map(|e| e.to_string()).unwrap_or_else(|| "无法解析主机".into()))));
        on_event(WsEvent::Closed);
        return Ok(());
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(10)));
    let handshake = if tls { tungstenite::client_tls(request, stream).map_err(|e| e.to_string()) } else { tungstenite::client::client(request, tungstenite::stream::MaybeTlsStream::Plain(stream)).map_err(|e| e.to_string()) };
    let (mut socket, resp) = match handshake {
        Ok(v) => v,
        Err(e) => {
            on_event(WsEvent::Error(format!("连接失败: {}", e)));
            on_event(WsEvent::Closed);
            return Ok(());
        }
    };
    match socket.get_mut() {
        tungstenite::stream::MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(None);
            let _ = s.set_write_timeout(None);
        }
        tungstenite::stream::MaybeTlsStream::Rustls(s) => {
            let _ = s.sock.set_read_timeout(None);
            let _ = s.sock.set_write_timeout(None);
        }
        _ => {}
    }
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).to_string()))
        .collect();
    on_event(WsEvent::Connected(resp.status().as_u16(), headers));

    set_nonblocking(socket.get_mut())?;
    let mut last_ping = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = socket.close(None);
            on_event(WsEvent::Closed);
            return Ok(());
        }
        // outgoing
        let pending: Vec<String> = outbox.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        let had_pending = !pending.is_empty();
        for text in pending {
            let msg = tungstenite::Message::text(text.clone());
            match socket.send(msg) {
                Ok(()) => on_event(WsEvent::Out(text)),
                Err(e) => on_event(WsEvent::Error(format!("发送失败: {}", e))),
            }
        }
        // incoming
        match socket.read() {
            Ok(msg) => match msg {
                tungstenite::Message::Text(t) => on_event(WsEvent::In(t.to_string())),
                tungstenite::Message::Binary(b) => on_event(WsEvent::In(format!("<binary {} bytes> {}", b.len(), String::from_utf8_lossy(&b)))),
                tungstenite::Message::Ping(p) => {
                    let _ = socket.write(tungstenite::Message::Pong(p));
                }
                tungstenite::Message::Pong(_) => {}
                tungstenite::Message::Close(_) => {
                    on_event(WsEvent::Closed);
                    return Ok(());
                }
                tungstenite::Message::Frame(_) => {}
            },
            Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            Err(tungstenite::Error::ConnectionClosed) | Err(tungstenite::Error::AlreadyClosed) => {
                on_event(WsEvent::Closed);
                return Ok(());
            }
            Err(e) => {
                on_event(WsEvent::Error(e.to_string()));
                on_event(WsEvent::Closed);
                return Ok(());
            }
        }
        if last_ping.elapsed().as_secs() >= 25 {
            let _ = socket.write(tungstenite::Message::Ping(tungstenite::Bytes::new()));
            last_ping = Instant::now();
        }
        if !had_pending {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_failure_reports_error_and_closed() {
        let prep = PreparedRequest { method: "GET".into(), url: "ws://10.255.255.1:9/".into(), headers: vec![], body: crate::net::BodyPayload::None };
        let cancel = Arc::new(AtomicBool::new(false));
        let outbox: Outbox = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            run(prep, cancel, outbox, move |ev| {
                let tag = match ev {
                    WsEvent::Error(e) => format!("error:{e}"),
                    WsEvent::Closed => "closed".into(),
                    WsEvent::Connected(..) => "connected".into(),
                    WsEvent::In(_) | WsEvent::Out(_) => "msg".into(),
                };
                let _ = tx.send(tag);
            });
        });
        let first = rx.recv_timeout(std::time::Duration::from_secs(15)).expect("first event");
        let second = rx.recv_timeout(std::time::Duration::from_secs(3)).expect("second event");
        assert!(first.starts_with("error:"), "got {first}");
        assert_eq!(second, "closed");
    }

    #[test]
    fn echo_roundtrip_against_local_server() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let hdr_x_test = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let h2 = hdr_x_test.clone();
            let mut srv = tungstenite::accept_hdr(tcp, move |req: &tungstenite::handshake::server::Request, resp: tungstenite::handshake::server::Response| {
                *h2.lock().unwrap() = req.headers().get("x-test").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                Ok(resp)
            }).unwrap();
            srv.send(tungstenite::Message::text(format!("welcome:{}", hdr_x_test.lock().unwrap()))).unwrap();
            loop {
                match srv.read().unwrap() {
                    tungstenite::Message::Text(t) => {
                        srv.send(tungstenite::Message::text(format!("echo: {t}"))).unwrap();
                        if t == "bye" {
                            let _ = srv.close(None);
                            break;
                        }
                    }
                    tungstenite::Message::Close(_) => break,
                    tungstenite::Message::Ping(p) => { let _ = srv.send(tungstenite::Message::Pong(p)); }
                    _ => {}
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            let _ = srv.read();
        });
        let prep = PreparedRequest { method: "GET".into(), url: format!("ws://{addr}/chat"), headers: vec![("X-Test".into(), "1".into())], body: crate::net::BodyPayload::None };
        let cancel = Arc::new(AtomicBool::new(false));
        let outbox: Outbox = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        let c2 = cancel.clone();
        let ob2 = outbox.clone();
        std::thread::spawn(move || {
            run(prep, c2, ob2, move |ev| {
                let tag = match &ev {
                    WsEvent::Connected(status, headers) => format!("connected:{status}:{}", headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("x-test")).map(|(_, v)| v.as_str()).unwrap_or("")),
                    WsEvent::In(t) => format!("in:{t}"),
                    WsEvent::Out(t) => format!("out:{t}"),
                    WsEvent::Error(e) => format!("error:{e}"),
                    WsEvent::Closed => "closed".into(),
                };
                let _ = tx.send(tag);
                if let WsEvent::Connected(..) = ev {
                    outbox.lock().unwrap().push("hello".into());
                    outbox.lock().unwrap().push("bye".into());
                }
            });
        });
        let mut got = Vec::new();
        while got.last().map(|s| s != "closed").unwrap_or(true) {
            let ev = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("event");
            got.push(ev);
        }
        assert_eq!(got[0], "connected:101:", "got {got:?}");
        assert_eq!(got[1], "out:hello", "got {got:?}");
        assert_eq!(got[2], "out:bye", "got {got:?}");
        assert!(got[3..].contains(&"in:welcome:1".to_string()), "got {got:?}");
        assert!(got[3..].contains(&"in:echo: hello".to_string()), "got {got:?}");
        assert!(got[3..].contains(&"in:echo: bye".to_string()), "got {got:?}");
        assert!(got[3..].contains(&"closed".to_string()), "got {got:?}");
        cancel.store(true, Ordering::Relaxed);
    }
}
