//! Desktop proxy interface.

// Release builds on Windows are windowed apps: no console window behind the GUI.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

use eframe::egui;
use proxy_gui::app::ProxyApp;

fn main() -> eframe::Result {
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
