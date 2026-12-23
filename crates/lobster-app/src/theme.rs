//! Colors, fonts and spacing.
//!
//! A living lobster is dark blue, and heat makes it red. The app uses the same code: blue is
//! data and links, and red is a change that is not saved or cannot be undone.

use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    RichText, Stroke, TextStyle, Theme, Ui, Vec2, Visuals,
};

/// The colors of one theme.
pub struct Palette {
    /// Behind tables and text.
    pub surface: Color32,
    /// Behind the side panels.
    pub panel: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    /// Data, links and the selection.
    pub live: Color32,
    /// Text on `live` and on `cooked`.
    pub on_color: Color32,
    /// A change that is not saved, and errors.
    pub cooked: Color32,
    /// The groups of a chart.
    pub series: [Color32; 6],
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static LIGHT: Palette = Palette {
    surface: rgb(0xF7FAFA),
    panel: rgb(0xDFE8EA),
    line: rgb(0xC0CED3),
    ink: rgb(0x10243A),
    muted: rgb(0x4F6472),
    live: rgb(0x1B4F9C),
    on_color: rgb(0xFFFFFF),
    cooked: rgb(0xC2352B),
    series: [
        rgb(0x1B4F9C),
        rgb(0xE07B4F),
        rgb(0x2F7358),
        rgb(0xB98A1E),
        rgb(0x8A5A9E),
        rgb(0x3C9AAE),
    ],
};

static DARK: Palette = Palette {
    surface: rgb(0x14222E),
    panel: rgb(0x0E1922),
    line: rgb(0x2C3F4E),
    ink: rgb(0xE6EEF1),
    muted: rgb(0x9BAEB9),
    live: rgb(0x82B1F2),
    on_color: rgb(0x0E1922),
    cooked: rgb(0xF27A69),
    series: [
        rgb(0x82B1F2),
        rgb(0xF0996F),
        rgb(0x6CC2A0),
        rgb(0xE0B84F),
        rgb(0xC39AD6),
        rgb(0x6CC6D8),
    ],
};

/// The colors for the current theme.
pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// The family for titles and for the names of things.
pub fn strong() -> FontFamily {
    FontFamily::Name("strong".into())
}

/// Text in the strong family.
pub fn title(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, strong()))
}

/// Sets the fonts and both themes.
pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    for (theme, palette) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals(theme, palette);
            style.spacing.item_spacing = Vec2::new(8.0, 7.0);
            style.spacing.button_padding = Vec2::new(11.0, 5.0);
            style.spacing.interact_size.y = 28.0;
            style.spacing.window_margin = Margin::same(18);
            style.text_styles = [
                (TextStyle::Small, FontId::proportional(12.0)),
                (TextStyle::Body, FontId::proportional(14.5)),
                (TextStyle::Button, FontId::proportional(14.5)),
                (TextStyle::Monospace, FontId::monospace(14.0)),
                (TextStyle::Heading, FontId::new(24.0, strong())),
            ]
            .into();
        });
    }
}

fn visuals(theme: Theme, p: &Palette) -> Visuals {
    let mut v = theme.default_visuals();
    v.panel_fill = p.surface;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = p.surface;
    v.faint_bg_color = p.panel.gamma_multiply(0.45);
    v.override_text_color = Some(p.ink);
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.live;
    v.error_fg_color = p.cooked;
    v.selection.bg_fill = p.live.gamma_multiply(0.22);
    v.selection.stroke = Stroke::new(1.5, p.live);
    v.table.header_fill = p.surface;
    v.table.header_stroke = Stroke::new(1.0, p.line);
    v.table.hovered_row_fill = Some(p.live.gamma_multiply(0.08));
    v.table.cell_margin = Margin::symmetric(8, 0);
    let widgets = &mut v.widgets;
    for (widget, fill, line) in [
        (&mut widgets.noninteractive, p.surface, p.line),
        (&mut widgets.inactive, p.panel, p.line),
        (&mut widgets.hovered, p.panel, p.live),
        (&mut widgets.active, p.panel, p.live),
        (&mut widgets.open, p.panel, p.live),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, line);
        widget.fg_stroke = Stroke::new(1.0, p.ink);
        widget.corner_radius = CornerRadius::same(6);
        widget.expansion = 0.0;
    }
    v
}

/// The system fonts that the app prefers: file, face of the text, file and face of the titles.
const SYSTEM_FONTS: [(&str, u32, &str, u32); 2] = [
    ("/System/Library/Fonts/Avenir Next.ttc", 7, "/System/Library/Fonts/Avenir Next.ttc", 2),
    ("C:\\Windows\\Fonts\\segoeui.ttf", 0, "C:\\Windows\\Fonts\\seguisb.ttf", 0),
];

/// Uses a system font when there is one, and the fonts of egui on other systems.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let mut titles = fonts.families[&FontFamily::Proportional].clone();
    let load = |path: &str, face: u32| {
        let mut font = FontData::from_owned(std::fs::read(path).ok()?);
        font.index = face;
        Some(Arc::new(font))
    };
    for (text_file, text_face, title_file, title_face) in SYSTEM_FONTS {
        if let (Some(text), Some(title)) =
            (load(text_file, text_face), load(title_file, title_face))
        {
            fonts.font_data.insert("text".into(), text);
            fonts.font_data.insert("title".into(), title);
            fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "text".into());
            titles.insert(0, "title".into());
        }
    }
    fonts.families.insert(strong(), titles);
    fonts
}
