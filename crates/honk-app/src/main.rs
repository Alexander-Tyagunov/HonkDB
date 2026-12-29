//! The HonkDB desktop app: browse, query, import and analyze databases.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod add_field;
mod analyze;
mod app;
mod charts;
mod chosen;
mod cited;
mod cloud;
mod command;
mod confirm;
mod connect;
mod data;
mod delete_history;
mod draw;
mod entry;
mod export;
mod files;
mod frame;
mod grid;
mod help;
mod history;
mod import;
mod import_fields;
mod import_tab;
mod indexes;
mod insights;
mod knowledge;
mod label;
mod lanes;
mod license;
mod live;
mod markdown;
mod mascot;
mod notes;
mod paint;
mod plates;
mod plot;
mod plot_controls;
mod query;
mod record;
mod records;
mod relief;
mod rename;
mod retype;
mod ring;
mod rules;
mod scale;
mod scene;
mod schema;
mod share;
mod shot;
mod space;
mod stage;
mod start;
mod steps;
mod suggest;
mod task;
#[cfg(test)]
#[path = "../../test_dir.rs"]
mod test_dir;
#[cfg(test)]
mod tests;
mod theme;
mod tree;
mod ui;
mod unlock;
mod values;
mod web_view;
mod workspace;
mod zones;

use std::path::PathBuf;

use honk_connections::{self as connections, known, program, vault};

/// Opens the window. An argument is the path of a database to open.
fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([900.0, 560.0])
        // The background goes up behind the buttons of the window.
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    if let Some(icon) = mascot::icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let result = eframe::run_native(
        "HonkDB",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            scene::install(&cc.egui_ctx, cc.wgpu_render_state.as_ref());
            let list = known::List::of_user();
            let license = license::ask(&list);
            let mut app = app::App::of_user(&cc.egui_ctx, path.as_deref(), list);
            app.license = license;
            Ok(Box::new(app))
        }),
    );
    // The app has no terminal on Windows, so without this window an error would show nothing.
    #[cfg(windows)]
    if let Err(error) = &result {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("HonkDB")
            .set_description(format!(
                "HonkDB cannot open its window: {error}\n\nYour databases are not changed. An update \
                 of Windows or of the graphics driver can help."
            ))
            .show();
    }
    result
}
