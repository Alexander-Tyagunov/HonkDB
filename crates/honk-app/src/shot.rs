//! Takes the picture of one chart from the window, for a PNG file.
//!
//! The file gets a part of the frame that the window shows, so it has the angle and the colors of
//! the screen. Nothing else can be in it: during the picture, the pointer has no effect, so there
//! is no hint. The chart hides its buttons, the app shows no message, and the picture waits while
//! another layer is over the chart or while the chart is not completely in the window.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui::{
    Align, Color32, ColorImage, Context, Event, IconData, Id, LayerId, RawInput, Rect, Ui,
    style::ScrollAnimation,
};
use eframe::icon_data::IconDataExt;

/// The equal frames before the picture. A hint of the last frame is gone after two of them.
const CALM: u32 = 3;
/// After this time, a picture with a little noise in its light is better than none. In seconds.
const PATIENCE: f64 = 8.0;
/// Then something stays over the chart.
const LIMIT: f64 = 12.0;
/// The empty edge of the picture, in points.
const EDGE: f32 = 16.0;
pub const TOO_LARGE: &str = "The chart does not fit in the window, so there can be no picture of \
                             it. Make the window larger, or save another kind of file.";

type Pixels = Arc<Mutex<Option<Arc<ColorImage>>>>;

/// A wanted picture. Only one can exist, and it is in the memory of the window, because the chart
/// is deep inside of a view.
#[derive(Clone)]
struct Shot {
    /// The chart, see [`frame`].
    id: Id,
    path: PathBuf,
    since: f64,
    /// The place of the chart in the last frame.
    area: Option<Rect>,
    /// The number of equal frames.
    calm: u32,
    is_moving: bool,
    /// The answer of the window, after the question.
    pixels: Option<Pixels>,
}

/// A finished picture, and the file for it.
pub struct Taken {
    pub path: PathBuf,
    image: Arc<ColorImage>,
    area: Rect,
    /// Pixels for each point.
    scale: f32,
}

fn get(ctx: &Context) -> Option<Shot> {
    ctx.data(|d| d.get_temp::<Option<Shot>>(Id::unique("shot"))).flatten()
}

fn set(ctx: &Context, shot: Option<Shot>) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("shot"), shot));
}

/// Asks for the picture of the chart `id`.
pub fn start(ctx: &Context, id: Id, path: PathBuf) {
    let since = ctx.input(|i| i.time);
    let shot = Shot { id, path, since, area: None, calm: 0, is_moving: false, pixels: None };
    set(ctx, Some(shot));
    ctx.request_repaint();
}

/// Returns `true` while the app takes a picture.
pub fn is_on(ctx: &Context) -> bool {
    get(ctx).is_some()
}

/// Returns `true` while the app takes the picture of the chart `id`. It then has no buttons.
pub fn is_of(ctx: &Context, id: Id) -> bool {
    get(ctx).is_some_and(|shot| shot.id == id)
}

/// Returns `false` when the chart `id` is larger than its place in the window.
pub fn fits(ctx: &Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp(id.with("fits"))).unwrap_or(true)
}

/// Something still moves, so the picture waits.
pub fn wait(ctx: &Context) {
    if let Some(shot) = get(ctx) {
        set(ctx, Some(Shot { is_moving: true, ..shot }));
    }
}

/// Shows a chart that can become a picture.
pub fn frame<R>(ui: &mut Ui, id: Id, content: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let is_other = is_on(&ctx) && !is_of(&ctx, id);
    let shown = ui.scope(|ui| {
        if is_other {
            // A long text must not go into the chart next to it.
            let mut clip = ui.clip_rect();
            clip.min.x = clip.min.x.max(ui.max_rect().left());
            clip.max.x = clip.max.x.min(ui.max_rect().right());
            ui.set_clip_rect(clip);
        }
        content(ui)
    });
    let (room, size) = (window(ui).size(), shown.response.rect.size());
    ctx.data_mut(|d| d.insert_temp(id.with("fits"), size.x <= room.x && size.y <= room.y));
    if let Some(shot) = get(&ctx).filter(|shot| shot.id == id && shot.pixels.is_none()) {
        set(&ctx, Some(look(ui, shot, shown.response.rect)));
    }
    shown.inner
}

/// The part of the window where the chart can be. The place of a chart can have a small error.
fn window(ui: &Ui) -> Rect {
    ui.clip_rect().intersect(ui.ctx().content_rect()).expand(0.5)
}

/// Checks the frame, and asks the window for its pixels when it is good.
fn look(ui: &Ui, mut shot: Shot, area: Rect) -> Shot {
    let ctx = ui.ctx();
    let is_whole = window(ui).contains_rect(area);
    if !is_whole {
        ui.scroll_to_rect_animation(area, Some(Align::Center), ScrollAnimation::none());
    }
    let is_late = ctx.input(|i| i.time) - shot.since > PATIENCE;
    let is_still = shot.area == Some(area) && (is_late || !shot.is_moving);
    let is_good = is_whole && is_still && !is_covered(ctx, ui.layer_id(), area);
    shot.calm = if is_good { shot.calm + 1 } else { 0 };
    shot.area = Some(area);
    shot.is_moving = false;
    if shot.calm >= CALM {
        let pixels = Pixels::default();
        shot.pixels = Some(Arc::clone(&pixels));
        let window = ctx.clone();
        // The window answers with the pixels of this frame.
        ctx.request_screenshot(move |image| {
            if let Ok(mut place) = pixels.lock() {
                *place = Some(image);
            }
            window.request_repaint();
        });
    }
    shot
}

/// Returns `true` when a dialog, a menu or a hint is over the chart.
fn is_covered(ctx: &Context, own: LayerId, area: Rect) -> bool {
    ctx.memory(|m| {
        let layers = m.areas().visible_layer_ids();
        let mut others = layers.into_iter().filter(|layer| *layer != own);
        others.any(|layer| m.area_rect(layer.id).is_some_and(|rect| rect.intersects(area)))
    })
}

/// Takes the picture when it is there. Call it at the end of each frame.
pub fn poll(ctx: &Context) -> Option<Result<Taken, String>> {
    let shot = get(ctx)?;
    // The next frame must come without a movement of the pointer.
    ctx.request_repaint();
    let image = shot.pixels.as_ref().and_then(|pixels| pixels.lock().ok()?.take());
    let is_late = ctx.input(|i| i.time) - shot.since > LIMIT;
    let result = match (image, shot.area) {
        (Some(image), Some(area)) => {
            Ok(Taken { path: shot.path, image, area, scale: ctx.pixels_per_point() })
        }
        // The window became smaller after the dialog.
        (None, Some(_)) if !fits(ctx, shot.id) => Err(TOO_LARGE.to_owned()),
        _ if is_late => Err("There is no picture, because something is over the chart. Close it \
                             and export again."
            .to_owned()),
        _ => return None,
    };
    set(ctx, None);
    Some(result)
}

/// Removes the pointer and the keys from the input during a picture.
pub fn hold_input(ctx: &Context, input: &mut RawInput) {
    if !is_on(ctx) {
        return;
    }
    // The end of a click or of a key stays, or it would be down for ever.
    input.events.retain(|event| {
        !matches!(
            event,
            Event::PointerMoved(_)
                | Event::MouseMoved(_)
                | Event::MouseWheel { .. }
                | Event::Zoom(_)
                | Event::Touch { .. }
                | Event::Text(_)
                | Event::Key { pressed: true, .. }
                | Event::PointerButton { pressed: true, .. }
        )
    });
    input.events.push(Event::PointerGone);
}

impl Taken {
    /// The bytes of a PNG file. It has only pixels, and no text about the app or the person.
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let part = cut(&self.image, self.area, self.scale).ok_or("The picture is empty.")?;
        let image = with_edge(&part, (EDGE * self.scale).round() as usize);
        let rgba = image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b(), 255]).collect();
        let [width, height] = image.resolution().map(|side| side as u32);
        IconData { rgba, width, height }.to_png_bytes()
    }
}

/// The pixels of a part of the window. A pixel that is only partly inside belongs to a neighbor.
fn cut(image: &ColorImage, area: Rect, scale: f32) -> Option<ColorImage> {
    // The place of a chart can have a very small error after a scroll.
    let inside = |from: f32, to: f32, most: usize| {
        let from = (from * scale - 0.01).ceil().max(0.0) as usize;
        let to = ((to * scale + 0.01).floor().max(0.0) as usize).min(most);
        (to > from).then(|| (from, to - from))
    };
    let (x, width) = inside(area.left(), area.right(), image.width())?;
    let (y, height) = inside(area.top(), area.bottom(), image.height())?;
    Some(image.region_by_pixels([x, y], [width, height]))
}

/// Puts an empty edge around a picture. It has the color of the page, and not what is there.
fn with_edge(part: &ColorImage, edge: usize) -> ColorImage {
    let page = part.pixels().first().copied().unwrap_or(Color32::WHITE);
    let [width, height] = part.resolution();
    let mut image = ColorImage::filled([width + 2 * edge, height + 2 * edge], page);
    let wide = image.width();
    for (y, row) in part.pixels().chunks_exact(width).enumerate() {
        let start = (y + edge) * wide + edge;
        image.pixels_mut()[start..start + width].copy_from_slice(row);
    }
    image
}

/// Gives the pixels in a test, which has no window. Returns the place of the chart, or `None`
/// before the app asks for them.
#[cfg(test)]
pub fn answer(ctx: &Context, image: impl FnOnce() -> ColorImage) -> Option<Rect> {
    let shot = get(ctx)?;
    *shot.pixels?.lock().ok()? = Some(Arc::new(image()));
    shot.area
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use eframe::egui::{Modifiers, PointerButton, pos2};

    use super::*;

    const PAGE: Color32 = Color32::from_rgb(250, 250, 250);
    const CHART: Color32 = Color32::from_rgb(1, 2, 3);
    const SECRET: Color32 = Color32::from_rgb(200, 0, 0);

    /// A window of 40 by 30 pixels with a chart from (10, 8) to (30, 20), and other things around.
    fn window() -> ColorImage {
        let color = |i: usize| match (i % 40, i / 40) {
            (10, 8) => PAGE,
            (10..30, 8..20) => CHART,
            _ => SECRET,
        };
        ColorImage::new([40, 30], (0..40 * 30).map(color).collect())
    }

    #[test]
    fn a_picture_has_nothing_from_outside_of_the_chart() {
        // Less than one pixel more on each side does not reach the neighbor.
        for more in [0.0, 0.2] {
            let area = Rect::from_min_max(pos2(5.0, 4.0), pos2(15.0, 10.0)).expand(more);
            let part = cut(&window(), area, 2.0).unwrap();
            assert_eq!(part.resolution(), [20, 12]);
            assert!(!part.pixels().contains(&SECRET));
            let image = with_edge(&part, 3);
            assert_eq!(image.resolution(), [26, 18]);
            assert!(!image.pixels().contains(&SECRET));
            assert_eq!(image.pixels().iter().filter(|c| **c == CHART).count(), 20 * 12 - 1);
        }
        let outside = Rect::from_min_max(pos2(50.0, 4.0), pos2(60.0, 10.0));
        assert!(cut(&window(), outside, 2.0).is_none());
    }

    #[test]
    fn a_png_file_has_only_pixels() {
        let area = Rect::from_min_max(pos2(5.0, 4.0), pos2(15.0, 10.0));
        let image = Arc::new(window());
        let png = Taken { path: PathBuf::new(), image, area, scale: 2.0 }.png().unwrap();
        // After 8 bytes, each part has its length, its name, its data and a checksum.
        let (mut at, mut names) = (8, Vec::new());
        while at < png.len() {
            let length = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            names.push(String::from_utf8(png[at + 4..at + 8].to_vec()).unwrap());
            at += length + 12;
        }
        names.dedup();
        assert_eq!(names, ["IHDR", "IDAT", "IEND"]);
    }

    #[test]
    fn the_pointer_has_no_effect_during_a_picture() {
        let ctx = Context::default();
        let button = |pressed| Event::PointerButton {
            pos: pos2(1.0, 1.0),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let events = vec![Event::PointerMoved(pos2(1.0, 1.0)), button(true), button(false)];
        let mut input = RawInput { events: events.clone(), ..RawInput::default() };
        hold_input(&ctx, &mut input);
        assert_eq!(input.events, events);
        start(&ctx, Id::unique("chart"), PathBuf::new());
        hold_input(&ctx, &mut input);
        assert_eq!(input.events, [button(false), Event::PointerGone]);
    }
}
