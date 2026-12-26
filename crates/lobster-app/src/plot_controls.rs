//! The settings of the Plot screen. `lobster-plot` has the choices and the rules.

use eframe::egui::{ComboBox, Ui};
use lobster_core::Column;
use lobster_plot::{Plot, controls};

use crate::space::named;
use crate::theme::palette;

/// Shows the controls that the kind uses. `plot` has settings that fit after each change.
pub fn show(ui: &mut Ui, plot: &mut Plot, columns: &[Column]) {
    let mut change = None;
    ui.horizontal_wrapped(|ui| {
        for control in controls(plot, columns) {
            let shown = control.selected.map_or("", |i| control.choices[i].text.as_str());
            let text = named(control.name, shown, palette(ui));
            ComboBox::from_id_salt(("plot", control.name)).selected_text(text).show_ui(ui, |ui| {
                for (i, choice) in control.choices.iter().enumerate() {
                    if ui.selectable_label(control.selected == Some(i), &choice.text).clicked() {
                        change = Some(choice.change.clone());
                    }
                }
            });
        }
    });
    if let Some(change) = change {
        *plot = change.apply(plot, columns);
    }
}
