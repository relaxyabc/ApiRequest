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
    center_window(&app);
    #[cfg(debug_assertions)]
    run_script(app.as_weak());
    app.run().unwrap();
    state.borrow_mut().save_if_dirty();
}

/// Place the main window in the center of the primary monitor's work area.
fn center_window(app: &MainWindow) {
    const PREFERRED_WIDTH: f32 = 1280.0;
    const PREFERRED_HEIGHT: f32 = 760.0;
    let win = app.window();
    win.set_size(slint::LogicalSize::new(PREFERRED_WIDTH, PREFERRED_HEIGHT));
    #[cfg(windows)]
    unsafe {
        #[repr(C)]
        struct Rect {
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
        }
        extern "system" {
            fn SystemParametersInfoW(action: u32, param: u32, pv: *mut Rect, winini: u32) -> i32;
            fn GetDpiForSystem() -> u32;
            fn AdjustWindowRectExForDpi(rect: *mut Rect, style: u32, menu: i32, ex_style: u32, dpi: u32) -> i32;
        }
        let dpi = GetDpiForSystem();
        let dpi = if dpi == 0 { 96 } else { dpi };
        let scale = dpi as f32 / 96.0;
        let mut frame = Rect {
            left: 0,
            top: 0,
            right: (PREFERRED_WIDTH * scale).round() as i32,
            bottom: (PREFERRED_HEIGHT * scale).round() as i32,
        };
        const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
        if AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, 0, 0, dpi) == 0 {
            return;
        }
        let outer_w = frame.right - frame.left;
        let outer_h = frame.bottom - frame.top;
        let mut work = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        const SPI_GETWORKAREA: u32 = 0x0030;
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work, 0) != 0 {
            let x = work.left + (work.right - work.left - outer_w) / 2;
            let y = work.top + (work.bottom - work.top - outer_h) / 2;
            win.set_position(slint::PhysicalPosition::new(x, y));
        }
    }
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
