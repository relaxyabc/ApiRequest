use crate::net::PreparedRequest;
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
    let (mut socket, resp) = match tungstenite::connect(request) {
        Ok(v) => v,
        Err(e) => {
            on_event(WsEvent::Error(format!("连接失败: {}", e)));
            return Ok(());
        }
    };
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
