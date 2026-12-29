#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod io;
mod model;
mod net;
mod script;

mod store;
mod vars;

slint::include_modules!();

use std::path::PathBuf;

fn main() {
    let mut path: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--project" {
            path = args.next().map(PathBuf::from);
        }
    }
    let path = path.or_else(|| std::env::var("API_REQUEST_PROJECT").ok().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("project.apireq.json"));
    let (store, project) = match store::Store::open(path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let app = MainWindow::new().unwrap();
    let state = app::App::new(app.as_weak(), store, project);
    #[cfg(debug_assertions)]
    run_script(app.as_weak());
    app.run().unwrap();
    state.borrow_mut().save_if_dirty();
}

/// Debug-only helper: dispatch synthetic input events, e.g. API_REQUEST_SCRIPT="rc 60 166;lc 30 120;key abc".
/// Steps run on the UI thread via invoke_from_event_loop; waits happen on a helper thread.
#[cfg(debug_assertions)]
fn run_script(weak: slint::Weak<MainWindow>) {
    let Ok(script) = std::env::var("API_REQUEST_SCRIPT") else { return };
    if script.is_empty() {
        return;
    }
    let steps: Vec<(String, String)> = script
        .split(';')
        .filter_map(|p| {
            let mut it = p.trim().splitn(2, ' ');
            Some((it.next()?.to_string(), it.next().unwrap_or("").to_string()))
        })
        .collect();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(800));
        for (kind, arg) in steps {
            let w = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(app) = w.upgrade() else { return };
                let win = app.window();
                match kind.as_str() {
                    "rc" | "lc" | "down" | "up" => {
                        let mut it = arg.split_whitespace();
                        let x: f32 = it.next().unwrap_or("0").parse().unwrap_or(0.0);
                        let y: f32 = it.next().unwrap_or("0").parse().unwrap_or(0.0);
                        let pos = slint::LogicalPosition::new(x, y);
                        let btn = if kind == "rc" { slint::platform::PointerEventButton::Right } else { slint::platform::PointerEventButton::Left };
                        if kind == "down" || kind == "lc" || kind == "rc" {
                            let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::PointerPressed { position: pos, button: btn });
                        }
                        if kind == "up" || kind == "lc" || kind == "rc" {
                            let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::PointerReleased { position: pos, button: btn });
                        }
                    }
                    "k" => {
                        let key = match arg.trim() {
                            "down" => slint::platform::Key::DownArrow,
                            "up" => slint::platform::Key::UpArrow,
                            "return" => slint::platform::Key::Return,
                            "esc" => slint::platform::Key::Escape,
                            _ => slint::platform::Key::Return,
                        };
                        let t: slint::SharedString = key.into();
                        let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::KeyPressed { text: t.clone() });
                        let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::KeyReleased { text: t });
                    }
                    "kd" | "ku" => {
                        let key = match arg.trim() {
                            "ctrl" => slint::platform::Key::Control,
                            "shift" => slint::platform::Key::Shift,
                            _ => slint::platform::Key::Control,
                        };
                        let t: slint::SharedString = key.into();
                        if kind == "kd" {
                            let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::KeyPressed { text: t });
                        } else {
                            let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::KeyReleased { text: t });
                        }
                    }
                    "key" => {
                        for ch in arg.chars() {
                            let t: slint::SharedString = ch.to_string().into();
                            let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::KeyPressed { text: t.clone() });
                            let _ = win.dispatch_event_with_result(slint::platform::WindowEvent::KeyReleased { text: t });
                        }
                    }
                    "w" => {
                        let ms: u64 = arg.trim().parse().unwrap_or(1000);
                        std::thread::sleep(std::time::Duration::from_millis(ms.min(9000)));
                    }
                    _ => {}
                }
            });
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
    });
}
