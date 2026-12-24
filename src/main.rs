#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod io;
mod model;
mod net;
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
    app.run().unwrap();
    state.borrow_mut().save_if_dirty();
}
