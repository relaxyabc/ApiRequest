use crate::net::PreparedRequest;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum StreamEvent {
    Connected(u16, Vec<(String, String)>),
    Sse { event: String, id: String, data: String },
    Text(String),
    Error(String),
    Closed,
}

pub fn run(prep: PreparedRequest, cancel: Arc<AtomicBool>, mut on_event: impl FnMut(StreamEvent) + Send + 'static) {
    let _ = run_inner(prep, &cancel, &mut on_event);
    on_event(StreamEvent::Closed);
}

fn run_inner(prep: PreparedRequest, cancel: &Arc<AtomicBool>, on_event: &mut impl FnMut(StreamEvent)) -> anyhow::Result<()> {
    let (status, headers, resp) = match super::http::open_stream(&prep) {
        Ok(v) => v,
        Err(e) => {
            on_event(StreamEvent::Error(e.to_string()));
            return Ok(());
        }
    };
    on_event(StreamEvent::Connected(status, headers));
    if status >= 400 {
        let body = resp.text().unwrap_or_default();
        on_event(StreamEvent::Error(format!("HTTP {} {}", status, body)));
        return Ok(());
    }
    let reader = BufReader::new(resp);
    let mut event = String::new();
    let mut id = String::new();
    let mut data: Vec<String> = Vec::new();
    let start = Instant::now();
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                on_event(StreamEvent::Error(format!("读取流失败: {}", e)));
                break;
            }
        };
        let line = line.trim_end_matches('\r').to_string();
        if line.is_empty() {
            if !data.is_empty() {
                on_event(StreamEvent::Sse { event: std::mem::take(&mut event), id: std::mem::take(&mut id), data: data.join("\n") });
                data.clear();
            } else {
                event.clear();
                id.clear();
            }
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        let (key, value) = match line.find(':') {
            Some(idx) => {
                let v = line[idx + 1..].to_string();
                let v = v.strip_prefix(' ').map(|s| s.to_string()).unwrap_or(v);
                (line[..idx].to_string(), v)
            }
            None => (line.clone(), String::new()),
        };
        match key.as_str() {
            "event" => event = value,
            "data" => data.push(value),
            "id" => id = value,
            "retry" => {}
            _ => on_event(StreamEvent::Text(line)),
        }
    }
    let _ = start;
    if !data.is_empty() {
        on_event(StreamEvent::Sse { event, id, data: data.join("
") });
    }
    Ok(())
}

pub fn sleep_cancel(ms: u64, cancel: &AtomicBool) {
    let step = 50;
    let mut waited = 0;
    while waited < ms {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(step.min(ms - waited)));
        waited += step;
    }
}
