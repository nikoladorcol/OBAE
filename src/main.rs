#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod crash_log;
mod dsp;
mod media;
mod model;
mod ui;

use eframe::egui;
use std::sync::Arc;

fn load_app_icon() -> egui::IconData {
    static ICON_RGBA: &[u8] = include_bytes!("../assets/obae_icon_128.rgba");
    egui::IconData {
        rgba: ICON_RGBA.to_vec(),
        width: 128,
        height: 128,
    }
}

fn main() -> eframe::Result<()> {
    crash_log::install_panic_hook();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TinyDAW")
            .with_icon(Arc::new(load_app_icon()))
            .with_inner_size([1440.0, 840.0])
            .with_min_inner_size([1040.0, 640.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        "TinyDAW",
        options,
        Box::new(|cc| Ok(Box::new(ui::ObaeApp::new(cc)))),
    )
}
