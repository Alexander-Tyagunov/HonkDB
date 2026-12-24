//! Colors, fonts and motion. `docs/design.md` has the rules.
//!
//! The colors are those of the lobster: the night of its mask, the sand of its hat, the blue of its
//! bandana for what you can select, and its own red for the main action and for the answer of a chart.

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
    /// Behind everything.
    pub base: Color32,
    /// Cards and tables.
    pub raised: Color32,
    /// Menus and floating panels.
    pub overlay: Color32,
    /// A control, and one under the pointer.
    pub quiet: Color32,
    pub lit: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    /// Links, the focus and the selection.
    pub live: Color32,
    /// The fill of the main button.
    pub press: Color32,
    /// Text on `press` and on `cooked`.
    pub on_color: Color32,
    /// A change that is not saved, and errors. It is not the red of the lobster, and a sign or a text
    /// is always with it.
    pub cooked: Color32,
    /// The groups of a chart, in a fixed order.
    pub series: [Color32; 8],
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

/// The sidebar on both themes: the color of the mask at night.
pub const NIGHT: Color32 = rgb(0x1F1730);

static LIGHT: Palette = Palette {
    is_dark: false,
    base: rgb(0xFFFCF6),
    raised: rgb(0xFFFFFF),
    overlay: rgb(0xFFFFFF),
    quiet: rgb(0xF6EFE1),
    lit: rgb(0xEFE4CE),
    line: rgb(0xE8DDC8),
    ink: rgb(0x241A38),
    muted: rgb(0x6B5F7D),
    live: rgb(0x2F55C4),
    press: rgb(0xC42A22),
    on_color: rgb(0xFFFFFF),
    cooked: rgb(0x8E1277),
    hot: rgb(0xE63A1E),
    mark: rgb(0x8F86A0),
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
    scale: [rgb(0xF3DFB8), rgb(0xB9853F)],
};

static DARK: Palette = Palette {
    is_dark: true,
    base: rgb(0x150F20),
    raised: rgb(0x1D162B),
    overlay: rgb(0x281F3A),
    quiet: rgb(0x251C36),
    lit: rgb(0x33264D),
    line: rgb(0x3A2E52),
    ink: rgb(0xF8EBD2),
    muted: rgb(0xA99DB8),
    live: rgb(0x8FAEFF),
    press: rgb(0xFF4B2E),
    on_color: rgb(0x1A1028),
    cooked: rgb(0xFF86C0),
    hot: rgb(0xFF4B2E),
    mark: rgb(0x756A8C),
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
    scale: [rgb(0x4B3A7C), rgb(0xF3DFB8)],
};

/// The colors for the current theme.
pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// Gives a part of the window the dark theme. The sidebar has it on both themes.
pub fn at_night(ui: &mut Ui) {
    *ui.visuals_mut() = visuals(Theme::Dark, &DARK);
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
            style.spacing.button_padding = Vec2::new(12.0, 6.0);
            style.spacing.interact_size.y = 32.0;
            style.spacing.combo_width = 90.0;
            style.spacing.window_margin = Margin::same(24);
            style.spacing.menu_margin = Margin::same(8);
            style.spacing.scroll.bar_width = 6.0;
            // A pull past the edge must not move the page away from its toolbar.
            style.spacing.scroll.kinetic.rubber_band = false;
            style.text_styles = [
                (TextStyle::Small, FontId::proportional(11.5)),
                (TextStyle::Body, FontId::proportional(13.5)),
                (TextStyle::Button, FontId::new(13.5, medium())),
                (TextStyle::Monospace, FontId::monospace(13.5)),
                (TextStyle::Heading, FontId::new(26.0, display())),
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
    v.faint_bg_color = p.line.gamma_multiply(0.25);
    v.override_text_color = Some(p.ink);
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.live;
    v.error_fg_color = p.cooked;
    v.selection.bg_fill = p.live.gamma_multiply(0.22);
    v.selection.stroke = Stroke::new(1.5, p.live);
    v.table.header_fill = Color32::TRANSPARENT;
    v.table.header_stroke = Stroke::new(1.0, p.line);
    v.table.hovered_row_fill = Some(p.live.gamma_multiply(0.07));
    v.table.cell_margin = Margin::symmetric(12, 0);
    let widgets = &mut v.widgets;
    for (widget, fill, line) in [
        (&mut widgets.noninteractive, p.raised, p.line),
        (&mut widgets.inactive, p.quiet, p.line),
        (&mut widgets.hovered, p.lit, p.live.gamma_multiply(0.6)),
        (&mut widgets.active, p.lit, p.live),
        (&mut widgets.open, p.lit, p.live),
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

/// The shadow of a thing that floats.
pub fn shadow(p: &Palette, blur: u8) -> Shadow {
    let strength = if p.is_dark { 190 } else { 30 };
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
