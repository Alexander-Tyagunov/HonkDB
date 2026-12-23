//! The LobsterDB desktop app: browse, query, import and analyze one database file.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod analyze;
mod app;
mod charts;
mod command;
mod draw;
mod grid;
mod import;
mod layout;
mod plates;
mod query;
mod record;
mod records;
mod scale;
mod scene;
mod schema;
mod space;
mod start;
mod suggest;
mod task;
#[cfg(test)]
mod tests;
mod theme;
mod ui;
mod workspace;

use std::path::PathBuf;

/// Opens the window. An argument is the path of a database to open.
fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([820.0, 520.0])
        // The background goes up behind the buttons of the window.
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "LobsterDB",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            scene::install(&cc.egui_ctx, cc.wgpu_render_state.as_ref());
            Ok(Box::new(app::App::new(path.as_deref())))
        }),
    )
}
