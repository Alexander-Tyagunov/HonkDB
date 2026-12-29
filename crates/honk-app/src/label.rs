//! The fields for the name and the color of a database, see [`crate::connections::label`].

use eframe::egui::{
    Align2, Color32, FontId, Role, Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, vec2,
};
use egui_phosphor::regular as icon;

use crate::connections::label::LONGEST_NAME;
pub use crate::connections::label::{All, Label, Tint};
use crate::theme::{Palette, icons, note, palette};
use crate::ui::focus_ring;

pub trait Colored {
    fn color(self, p: &Palette) -> Color32;
}

impl Colored for Tint {
    fn color(self, p: &Palette) -> Color32 {
        // The order of the groups of a chart.
        let [blue, amber, green, red, violet, pink, ..] = p.series;
        match self {
            Self::Red => red,
            Self::Amber => amber,
            Self::Green => green,
            Self::Blue => blue,
            Self::Violet => violet,
            Self::Pink => pink,
        }
    }
}

pub trait Edited {
    /// The two questions. Returns `true` when the person pressed Enter in the name.
    fn edit(&mut self, ui: &mut Ui, width: f32, takes_focus: bool, is_optional: bool) -> bool;
}

impl Edited for Label {
    fn edit(&mut self, ui: &mut Ui, width: f32, takes_focus: bool, is_optional: bool) -> bool {
        let p = palette(ui);
        // In the form for a connection, these two are only an offer.
        let more = if is_optional { ", optional" } else { "" };
        let text = |text: &str| eframe::egui::RichText::new(text).color(p.muted);
        let label = ui.label(text(&format!("Name (shown only in this app){more}")));
        let input = TextEdit::singleline(&mut self.name)
            .char_limit(LONGEST_NAME)
            .hint_text("my website")
            .desired_width(width);
        let field = ui.add(input).labelled_by(label.id);
        if takes_focus {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
        ui.add_space(4.0);
        ui.label(text(&format!("Color{more}")));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for choice in std::iter::once(None).chain(Tint::ALL.map(Some)) {
                if swatch(ui, choice, self.color == choice) {
                    self.color = choice;
                }
            }
            ui.add_space(6.0);
            ui.label(note(self.color.map_or("No color", Tint::name), p));
        });
        enter
    }
}

/// One color to select. A check is on the selected one.
fn swatch(ui: &mut Ui, tint: Option<Tint>, is_selected: bool) -> bool {
    let p = palette(ui);
    let name = tint.map_or("No color", Tint::name);
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_selected, name));
    let painter = ui.painter();
    let (at, radius) = (rect.center(), if response.hovered() { 11.0 } else { 10.0 });
    let ink = match tint {
        Some(tint) => {
            painter.circle_filled(at, radius, tint.color(p));
            p.base
        }
        None => {
            painter.circle_stroke(at, radius - 0.5, Stroke::new(1.0, p.muted));
            p.ink
        }
    };
    if is_selected {
        painter.text(at, Align2::CENTER_CENTER, icon::CHECK, FontId::new(13.0, icons()), ink);
        let ring = Stroke::new(1.5, p.ink);
        painter.rect_stroke(rect, 14.0, ring, StrokeKind::Inside);
    }
    if response.has_focus() {
        focus_ring(painter, rect, 14.into(), p);
    }
    let is_clicked = response.clicked();
    response.on_hover_text(name);
    is_clicked
}
