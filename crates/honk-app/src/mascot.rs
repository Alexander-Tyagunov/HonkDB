//! The goose. The pictures are in `assets/mascot`.

use eframe::egui::{
    ColorImage, IconData, Id, Image, Response, TextureHandle, TextureOptions, Ui, vec2,
};

const GOOSE: &[u8] = include_bytes!("../../../assets/mascot/goose-1024.png");
const ICON: &[u8] = include_bytes!("../../../assets/mascot/app-icon-256.png");
/// The same face in a drawing for a small place, where the large one is not clear.
const SMALL: &[u8] = include_bytes!("../../../assets/mascot/app-icon-64.png");

/// The icon of the window and the dock.
pub fn icon() -> Option<IconData> {
    eframe::icon_data::from_png_bytes(ICON).ok()
}

/// Shows the mascot in a square with this side.
pub fn show(ui: &mut Ui, side: f32) -> Option<Response> {
    let texture = texture(ui, "mascot", GOOSE)?;
    let image = Image::new(&texture).fit_to_exact_size(vec2(side, side));
    Some(ui.add(image.alt_text("The HonkDB goose, angry and with a blue scarf")))
}

/// Shows the icon of the app in a small square with this side.
pub fn show_icon(ui: &mut Ui, side: f32) {
    if let Some(texture) = texture(ui, "app icon", SMALL) {
        let image = Image::new(&texture).fit_to_exact_size(vec2(side, side));
        ui.add(image);
    }
}

/// Reads a picture at its first use.
fn texture(ui: &Ui, name: &str, png: &[u8]) -> Option<TextureHandle> {
    let id = Id::unique(name);
    let known = ui.ctx().data(|d| d.get_temp::<TextureHandle>(id));
    if known.is_some() {
        return known;
    }
    let png = eframe::icon_data::from_png_bytes(png).ok()?;
    let size = [png.width as usize, png.height as usize];
    let image = ColorImage::from_rgba_unmultiplied(size, &png.rgba);
    // A drawing much smaller than its picture needs the steps between them.
    let options = TextureOptions {
        mipmap_mode: Some(eframe::egui::TextureFilter::Linear),
        ..TextureOptions::LINEAR
    };
    let texture = ui.ctx().load_texture(name, image, options);
    ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}
