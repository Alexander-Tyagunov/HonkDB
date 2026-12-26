//! The lobster in a hat. The drawings are in `assets/mascot`.

use eframe::egui::{
    ColorImage, IconData, Id, Image, Response, TextureHandle, TextureOptions, Ui, vec2,
};

const RIDER: &[u8] = include_bytes!("../../../assets/mascot/night-rider-1024.png");
const ICON: &[u8] = include_bytes!("../../../assets/mascot/icon-256.png");

/// The icon of the window and the dock.
pub fn icon() -> Option<IconData> {
    eframe::icon_data::from_png_bytes(ICON).ok()
}

/// Shows the lobster in a square with this side.
pub fn show(ui: &mut Ui, side: f32) -> Option<Response> {
    let texture = texture(ui, "mascot", RIDER)?;
    let image = Image::new(&texture).fit_to_exact_size(vec2(side, side));
    Some(ui.add(image.alt_text("The LobsterDB lobster, with a hat and a scarf")))
}

/// Shows the icon of the app in a square with this side.
pub fn show_icon(ui: &mut Ui, side: f32) {
    if let Some(texture) = texture(ui, "app icon", ICON) {
        let image = Image::new(&texture).fit_to_exact_size(vec2(side, side));
        ui.add(image.corner_radius(side * 0.23));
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
