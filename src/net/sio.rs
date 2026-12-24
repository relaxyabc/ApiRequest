use crate::net::PreparedRequest;
use rust_socketio::{ClientBuilder, Event, Payload};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub enum SioEvent {
    Connected,
    Event { name: String, data: String },
    Error(String),
    Closed,
}

pub type Outbox = Arc<Mutex<Vec<(String, String)>>>;

fn payload_text(p: &Payload) -> String {
    match p {
        #[allow(deprecated)]
        Payload::String(s) => s.clone(),
        Payload::Text(values) => {
            let parts: Vec<String> = values.iter().map(|v| v.to_string()).collect();
            parts.join(", ")
        }
        Payload::Binary(b) => format!("<binary {} bytes>", b.len()),
    }
}

/// `prep.url` may carry a namespace after `#`, e.g. `http://host:3000#/chat`.
pub fn run(prep: PreparedRequest, cancel: Arc<AtomicBool>, outbox: Outbox, tx: std::sync::mpsc::Sender<SioEvent>) {
    let (base, namespace) = match prep.url.split_once('#') {
        Some((b, ns)) => (b.to_string(), ns.to_string()),
        None => (prep.url.clone(), "/".to_string()),
    };
    let mut builder = ClientBuilder::new(base).namespace(namespace).reconnect(false);
    for (k, v) in &prep.headers {
        builder = builder.opening_header(k.clone(), v.clone());
    }
    let tx_any = tx.clone();
    let tx_msg = tx.clone();
    let tx_err = tx.clone();
    let tx_close = tx.clone();
    let builder = builder
        .on_any(move |event: Event, payload: Payload, _client: rust_socketio::RawClient| {
            if let Event::Custom(name) = event {
                let _ = tx_any.send(SioEvent::Event { name: name.to_string(), data: payload_text(&payload) });
            }
        })
        .on("message", move |payload, _| {
            let _ = tx_msg.send(SioEvent::Event { name: "message".into(), data: payload_text(&payload) });
        })
        .on("connect", |_, _| {})
        .on("error", move |payload, _| {
            let _ = tx_err.send(SioEvent::Error(payload_text(&payload)));
        })
        .on("close", move |_, _| {
            let _ = tx_close.send(SioEvent::Closed);
        });
    let client = match builder.connect() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(SioEvent::Error(format!("连接失败: {}", e)));
            let _ = tx.send(SioEvent::Closed);
            return;
        }
    };
    let _ = tx.send(SioEvent::Connected);
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = client.disconnect();
            let _ = tx.send(SioEvent::Closed);
            return;
        }
        let pending: Vec<(String, String)> = outbox.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        for (name, data) in pending {
            if let Err(e) = client.emit(name, Payload::from(data)) {
                let _ = tx.send(SioEvent::Error(format!("发送失败: {}", e)));
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}
