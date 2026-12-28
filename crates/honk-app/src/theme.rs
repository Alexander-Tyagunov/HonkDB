//! Colors, fonts and motion. `docs/design.md` has the rules.
//!
//! The window is a quiet warm gray, so that the data is what a person sees. The red of HonkDB is only
//! on the main action and on the answer of a chart.

use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Id,
    Margin, RichText, Shadow, Stroke, TextStyle, Theme, Ui, Vec2, Visuals,
    epaint::text::VariationCoords,
};
use egui_phosphor::Variant;

use crate::shot;

/// The colors of one theme.
pub struct Palette {
    pub is_dark: bool,
    /// The window and the sidebar, behind the sheet.
    pub window: Color32,
    /// The sheet with the content.
    pub base: Color32,
    /// Cards on the sheet.
    pub raised: Color32,
    /// Menus and floating panels.
    pub overlay: Color32,
    /// A control, and one under the pointer.
    pub quiet: Color32,
    pub lit: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    /// Links in a text, and the focus.
    pub live: Color32,
    /// The fill of the main button.
    pub press: Color32,
    /// Text on `press`.
    pub on_color: Color32,
    /// A change that is not saved, and errors. It is not the red of HonkDB, and a sign or a text
    /// is always with it.
    pub cooked: Color32,
    /// The groups of a chart, in a fixed order.
    pub series: [Color32; 8],
    /// The dots of the choices of a field, in the order of the choices.
    pub dots: [Color32; 4],
    /// The answer of a chart. One thing on each chart has it.
    pub hot: Color32,
    /// All other marks of a chart.
    pub mark: Color32,
    /// A low and a high block on the stage.
    pub scale: [Color32; 2],
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static LIGHT: Palette = Palette {
    is_dark: false,
    window: rgb(0xF1F0EE),
    base: rgb(0xFFFFFF),
    raised: rgb(0xFFFFFF),
    overlay: rgb(0xFFFFFF),
    quiet: rgb(0xF4F3F2),
    lit: rgb(0xEAE9E7),
    line: rgb(0xE9E8E6),
    ink: rgb(0x1E1D1B),
    muted: rgb(0x64615C),
    live: rgb(0x2B62BC),
    press: rgb(0xD3361E),
    on_color: rgb(0xFFFFFF),
    cooked: rgb(0x8A5200),
    hot: rgb(0xD3361E),
    mark: rgb(0xD3D0CA),
    series: [
        rgb(0x2F6BEB),
        rgb(0xB07A10),
        rgb(0x0E8F6C),
        rgb(0xE0523A),
        rgb(0x8A55E0),
        rgb(0xC9417F),
        rgb(0x5F7F1E),
        rgb(0x0F86A8),
    ],
    dots: [rgb(0xD9962B), rgb(0x2E9A6B), rgb(0x3E7BD6), rgb(0xA5A19A)],
    scale: [rgb(0xEDEAE5), rgb(0xBDB8AF)],
};

static DARK: Palette = Palette {
    is_dark: true,
    window: rgb(0x161615),
    base: rgb(0x1F1E1D),
    raised: rgb(0x252423),
    overlay: rgb(0x2A2928),
    quiet: rgb(0x2B2A29),
    lit: rgb(0x383735),
    line: rgb(0x343331),
    ink: rgb(0xECEAE6),
    muted: rgb(0xA5A19A),
    live: rgb(0x86AFF2),
    press: rgb(0xD43E27),
    on_color: rgb(0xFFFFFF),
    cooked: rgb(0xE5B25C),
    hot: rgb(0xD43E27),
    mark: rgb(0x4A4844),
    series: [
        rgb(0x4F86F7),
        rgb(0xB9821A),
        rgb(0x1BA37E),
        rgb(0xE8684F),
        rgb(0xA070F0),
        rgb(0xD65A9A),
        rgb(0x7E9F2E),
        rgb(0x2A9DBF),
    ],
    dots: [rgb(0xE0A94A), rgb(0x4DB587), rgb(0x6B9FEA), rgb(0x8B8780)],
    scale: [rgb(0x55524D), rgb(0xB5B0A6)],
};

/// The colors for the current theme.
pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// Text of medium weight, for controls.
pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

/// The family for the names of things.
pub fn strong() -> FontFamily {
    FontFamily::Name("strong".into())
}

/// The family for the names of views, with the shapes for large sizes.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

/// The name of a thing. A large one uses the shapes for large sizes.
pub fn title(text: impl Into<String>, size: f32) -> RichText {
    let family = if size >= 20.0 { display() } else { strong() };
    RichText::new(text).font(FontId::new(size, family)).extra_letter_spacing(if size >= 20.0 {
        -size * 0.022
    } else {
        0.0
    })
}

/// A quiet note next to a value.
pub fn note(text: impl Into<String>, p: &Palette) -> RichText {
    RichText::new(text).size(12.0).color(p.muted)
}

/// Sets the fonts and both themes.
pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    for (theme, palette) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals(theme, palette);
            style.animation_time = 0.14;
            style.spacing.item_spacing = Vec2::new(8.0, 8.0);
            style.spacing.button_padding = Vec2::new(10.0, 5.0);
            style.spacing.interact_size.y = 30.0;
            style.spacing.combo_width = 90.0;
            style.spacing.window_margin = Margin::same(24);
            style.spacing.menu_margin = Margin::same(6);
            style.spacing.scroll.bar_width = 6.0;
            // A pull past the edge must not move the page away from its toolbar.
            style.spacing.scroll.kinetic.rubber_band = false;
            style.text_styles = [
                (TextStyle::Small, FontId::proportional(11.5)),
                (TextStyle::Body, FontId::proportional(13.5)),
                (TextStyle::Button, FontId::new(13.5, medium())),
                (TextStyle::Monospace, FontId::monospace(13.5)),
                (TextStyle::Heading, FontId::new(17.0, strong())),
            ]
            .into();
        });
    }
}

fn visuals(theme: Theme, p: &Palette) -> Visuals {
    let mut v = theme.default_visuals();
    v.panel_fill = p.base;
    v.window_fill = p.overlay;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = shadow(p, 48);
    v.popup_shadow = shadow(p, 28);
    v.extreme_bg_color = p.quiet;
    // The quiet gray is nearly the one of a dialog, so a person would not see where a field is.
    v.text_edit_bg_color = Some(p.lit);
    v.faint_bg_color = p.line.gamma_multiply(0.25);
    v.override_text_color = Some(p.ink);
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.live;
    v.error_fg_color = p.cooked;
    v.selection.bg_fill = p.ink.gamma_multiply(0.12);
    v.selection.stroke = Stroke::new(1.5, p.live);
    v.table.header_fill = Color32::TRANSPARENT;
    v.table.header_stroke = Stroke::NONE;
    v.table.cell_margin = Margin::symmetric(12, 0);
    let widgets = &mut v.widgets;
    for (widget, fill, line) in [
        (&mut widgets.noninteractive, p.raised, Stroke::new(1.0, p.line)),
        (&mut widgets.inactive, p.quiet, Stroke::NONE),
        (&mut widgets.hovered, p.lit, Stroke::NONE),
        (&mut widgets.active, p.lit, Stroke::NONE),
        (&mut widgets.open, p.lit, Stroke::NONE),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = line;
        widget.fg_stroke = Stroke::new(1.0, p.ink);
        widget.corner_radius = CornerRadius::same(7);
        widget.expansion = 0.0;
    }
    // Only a check box and a slider use this fill, and they have no other edge.
    widgets.inactive.bg_fill = p.mark;
    v
}

/// The shadow of a thing that floats.
pub fn shadow(p: &Palette, blur: u8) -> Shadow {
    let strength = if p.is_dark { 110 } else { 26 };
    let color = Color32::from_black_alpha(strength);
    Shadow { offset: [0, (blur / 4) as i8], blur, spread: 0, color }
}

/// The font of the icons.
pub fn icons() -> FontFamily {
    FontFamily::Name("icons".into())
}

/// The two fonts of the app at the weights that the app uses. The fonts of egui stay behind them
/// for other scripts.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let inter = include_bytes!("../assets/InterVariable.ttf");
    let mono = include_bytes!("../assets/JetBrainsMonoVariable.ttf");
    let face = |bytes: &'static [u8], weight: f32, optical: Option<f32>| {
        let mut coords = VariationCoords::new([(b"wght", weight)]);
        if let Some(size) = optical {
            coords.push(b"opsz", size);
        }
        let tweak = FontTweak { coords, ..FontTweak::default() };
        Arc::new(FontData::from_static(bytes).tweak(tweak))
    };
    let faces = [
        ("inter", face(inter, 420.0, None)),
        ("inter-medium", face(inter, 520.0, None)),
        ("inter-strong", face(inter, 620.0, None)),
        ("inter-display", face(inter, 680.0, Some(32.0))),
        ("mono", face(mono, 450.0, None)),
    ];
    for (name, data) in faces {
        fonts.font_data.insert(name.into(), data);
    }
    egui_phosphor::add_to_fonts(&mut fonts, Variant::Regular);
    let behind = fonts.families[&FontFamily::Proportional].clone();
    let family = |first: &str| {
        let mut names = vec![first.to_owned()];
        names.extend(behind.iter().cloned());
        names.retain(|name| name != "phosphor");
        names
    };
    let families = [
        (FontFamily::Proportional, "inter"),
        (medium(), "inter-medium"),
        (strong(), "inter-strong"),
        (display(), "inter-display"),
    ];
    for (name, first) in families {
        fonts.families.insert(name, family(first));
    }
    // Inter has other letters at the places of the icons, so the icons are a family of their own.
    fonts.families.insert(icons(), vec!["phosphor".into()]);
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    fonts
}

fn reduce_id() -> Id {
    Id::unique("reduce motion")
}

/// Returns `true` when changes must be immediate.
pub fn is_motion_reduced(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(reduce_id()).unwrap_or(false))
}

/// Turns all movement on or off.
pub fn reduce_motion(ctx: &Context, reduce: bool) {
    ctx.data_mut(|d| d.insert_temp(reduce_id(), reduce));
}

/// Moves a number to `target`: fast at first, and slowly at the end. The first call starts there.
pub fn glide(ctx: &Context, id: Id, target: f32) -> f32 {
    /// The part of the way that is left becomes `1/e` in this time.
    const SECONDS: f32 = 0.055;
    let id = id.with("glide");
    let last: f32 = ctx.data(|d| d.get_temp(id)).unwrap_or(target);
    let step = 1.0 - (-ctx.input(|i| i.stable_dt).min(0.05) / SECONDS).exp();
    let mut now = last + (target - last) * step;
    if is_motion_reduced(ctx) || (target - now).abs() < 0.002 {
        now = target;
    } else {
        shot::wait(ctx);
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, now));
    now
}

/// [`glide`] between 0 and 1.
pub fn fade(ctx: &Context, id: Id, on: bool) -> f32 {
    glide(ctx, id, if on { 1.0 } else { 0.0 })
}

/// Goes from 0 to 1 once, after the thing with this id appears.
pub fn appear(ctx: &Context, id: Id, seconds: f32) -> f32 {
    if is_motion_reduced(ctx) {
        return 1.0;
    }
    let now = ctx.input(|i| i.time);
    let start = ctx.data_mut(|d| *d.get_temp_mut_or(id.with("appear"), now));
    let t = ((now - start) as f32 / seconds).clamp(0.0, 1.0);
    if t < 1.0 {
        shot::wait(ctx);
        ctx.request_repaint();
    }
    1.0 - (1.0 - t).powi(3)
}
