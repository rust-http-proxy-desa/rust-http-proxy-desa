//! Desktop proxy interface.

// Release builds on Windows are windowed apps: no console window behind the GUI.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

use std::panic::{self, AssertUnwindSafe};
use std::process::ExitCode;

use eframe::egui;
use proxy_gui::app::ProxyApp;
use proxy_gui::report::{self, Fatal};

fn main() -> ExitCode {
    // Without a console, an error that ends the app would go unseen: it is
    // logged and shown in a dialog instead.
    let log = report::log_path(&proxy_core::config::default_config_dir());
    report::install_panic_hook(log.clone());
    let fatal = match panic::catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => return ExitCode::SUCCESS,
        Ok(Err(e)) => Fatal::Window(e.to_string()),
        Err(payload) => Fatal::Panic(report::payload_text(&*payload)),
    };
    report::report(&fatal, &log);
    ExitCode::FAILURE
}

fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 650.0]),
        ..Default::default()
    };
    eframe::run_native(
        "HTTP cache proxy",
        options,
        Box::new(|cc| Ok(Box::new(ProxyApp::new(cc)))),
    )
}
