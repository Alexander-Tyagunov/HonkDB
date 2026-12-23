//! The LobsterDB desktop app: browse, query, import and analyze one database file.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod analyze;
mod app;
mod charts;
mod grid;
mod import;
mod plates;
mod query;
mod record;
mod records;
mod scatter;
mod schema;
mod start;
mod suggest;
mod task;
#[cfg(test)]
mod tests;
mod theme;
mod workspace;

use std::path::PathBuf;

/// Opens the window. An argument is the path of a database to open.
fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([820.0, 520.0]);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "LobsterDB",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::new(app::App::new(path.as_deref())))
        }),
    )
}
