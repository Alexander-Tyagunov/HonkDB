//! Draws a table of numbers as lit blocks. `stage.wgsl` follows the light.
//!
//! Each frame adds a few rays for each pixel to the mean of the frames before. This mean has grain
//! at first, so the window shows a quick drawing without grain, and the mean comes over it when it
//! is clean. Then the drawing stops.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use eframe::egui::{Color32, Id, PaintCallbackInfo, Painter, Rgba};
use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;

use crate::scene::{Camera, Vec3, target_format};

const SUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const CELLS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
/// The numbers of `Stage` in the shader.
const UNIFORMS: usize = 13 * 4;
/// More frames than this do not change the picture.
pub const FRAMES: u32 = 420;
/// Between these numbers of frames, the mean takes the place of the quick drawing.
const CLEAN: (f32, f32) = (220.0, 340.0);
/// A mean with fewer pixels than this part is not better than the quick drawing.
const LEAST_PART: f32 = 0.5;
/// A larger picture than this is drawn smaller, so that each computer can follow.
const MAX_PIXELS: f32 = 2_400_000.0;

/// The blocks and the camera. Two equal scenes are one picture.
#[derive(Clone, PartialEq)]
pub struct Scene {
    pub columns: usize,
    pub rows: usize,
    /// Half the width, the height and half the depth of the grid.
    pub half: Vec3,
    /// For each cell: the height, the tone and the glow, from 0 to 1.
    pub cells: Vec<[f32; 4]>,
    pub camera: Camera,
    /// The distance between the lines of the scale, as a part of the highest block.
    pub scale: f32,
    pub is_dark: bool,
    /// A low, a high and a glowing block.
    pub colors: [Color32; 3],
}

/// The part of a cell that its block fills.
pub const FILL: f32 = 0.80;

impl Scene {
    /// `clean` is the part of the mean in the image, and `place` the area in the window in pixels.
    fn uniforms(
        &self,
        size: [u32; 2],
        frame: u32,
        pointed: Option<usize>,
        clean: f32,
        place: [f32; 4],
    ) -> [f32; UNIFORMS] {
        let camera = &self.camera;
        let (right, up, back) = camera.axes();
        let eye = camera.eye();
        let tall = camera.lens;
        let wide = tall * camera.area.width() / camera.area.height().max(1.0);
        let row = |v: Vec3, w: f32| [v[0], v[1], v[2], w];
        let color = |c: Color32| Rgba::from(c).to_array();
        let pointed = pointed.map_or(-1.0, |i| i as f32);
        let cell =
            (2.0 * self.half[0] / self.columns as f32).min(2.0 * self.half[2] / self.rows as f32);
        let rows = [
            row(right, wide),
            row(up, tall),
            row(back, camera.distance),
            row(eye, 0.0),
            [self.columns as f32, self.rows as f32, self.half[0], self.half[2]],
            [FILL, self.half[1], cell * 0.07, 0.9],
            [frame as f32, 2.0, if self.is_dark { 1.0 } else { 0.0 }, pointed],
            [self.scale, 0.0, 0.0, 0.0],
            color(self.colors[0]),
            color(self.colors[1]),
            color(self.colors[2]),
            [size[0] as f32, size[1] as f32, clean, 0.0],
            place,
        ];
        let mut out = [0.0; UNIFORMS];
        out.copy_from_slice(rows.as_flattened());
        out
    }

    /// The first block on the way of a ray from the camera, like in the shader.
    pub fn cell_at(&self, at: eframe::egui::Pos2) -> Option<usize> {
        let (from, dir) = self.camera.ray(at);
        let size =
            [2.0 * self.half[0] / self.columns as f32, 2.0 * self.half[2] / self.rows as f32];
        let mut nearest = (f32::MAX, None);
        for (i, cell) in self.cells.iter().enumerate() {
            let center = [
                (i % self.columns) as f32 * size[0] + size[0] / 2.0 - self.half[0],
                (i / self.columns) as f32 * size[1] + size[1] / 2.0 - self.half[2],
            ];
            // A low block is hard to hit, so the pointer also finds its place on the floor.
            let height = (cell[0] * self.half[1]).max(0.01);
            let low = [center[0] - size[0] / 2.0, 0.0, center[1] - size[1] / 2.0];
            let high = [center[0] + size[0] / 2.0, height, center[1] + size[1] / 2.0];
            let (mut near, mut far) = (0.0_f32, f32::MAX);
            for axis in 0..3 {
                let a = (low[axis] - from[axis]) / dir[axis];
                let b = (high[axis] - from[axis]) / dir[axis];
                near = near.max(a.min(b));
                far = far.min(a.max(b));
            }
            if near < far && near < nearest.0 {
                nearest = (near, Some(i));
            }
        }
        nearest.1
    }
}

/// How fast this computer is: the slow frames in a row, and the part of the pixels it draws.
#[derive(Clone, Copy)]
struct Pace {
    slow: u32,
    part: f32,
}

impl Pace {
    /// Six slow frames in a row are a slow computer, and not another program for a moment.
    fn after(self, seconds: f32) -> Self {
        if seconds < 0.034 {
            return Self { slow: 0, ..self };
        }
        if self.slow < 5 {
            return Self { slow: self.slow + 1, ..self };
        }
        Self { slow: 0, part: (self.part * 0.6).max(0.1) }
    }
}

/// Draws the scene into the area of its camera. `done` counts the frames of an equal scene, and
/// the caller asks for more frames until [`FRAMES`].
pub fn paint(painter: &Painter, scene: Scene, pointed: Option<usize>, done: &Arc<AtomicU32>) {
    let rect = scene.camera.area;
    let id = Id::unique("stage pace");
    let ctx = painter.ctx();
    let mut pace = ctx.data(|d| d.get_temp(id)).unwrap_or(Pace { slow: 0, part: 1.0 });
    let count = done.load(Ordering::Relaxed);
    if count < FRAMES {
        // The time since the last frame is only the speed when the frames follow each other.
        if count > 2 {
            pace = pace.after(ctx.input(|i| i.unstable_dt));
            ctx.data_mut(|d| d.insert_temp(id, pace));
        }
        ctx.request_repaint();
    }
    let format = target_format(painter.ctx());
    let draw = Draw { scene, pointed, format, part: pace.part, done: Arc::clone(done) };
    painter.add(Callback::new_paint_callback(rect, draw));
}

struct Draw {
    scene: Scene,
    pointed: Option<usize>,
    format: wgpu::TextureFormat,
    part: f32,
    done: Arc<AtomicU32>,
}

struct Gpu {
    uniforms: wgpu::Buffer,
    stage_layout: wgpu::BindGroupLayout,
    picture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    trace: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    current: Option<Current>,
}

/// The picture so far, and what it shows.
struct Current {
    scene: Scene,
    size: [u32; 2],
    sum: wgpu::TextureView,
    cells: wgpu::Texture,
    stage: wgpu::BindGroup,
    picture: wgpu::BindGroup,
    frames: u32,
    is_moving: bool,
}

impl CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let area = self.scene.camera.area.size() * screen.pixels_per_point;
        let scale = ((MAX_PIXELS / (area.x * area.y).max(1.0)).min(1.0) * self.part).sqrt();
        let limit = device.limits().max_texture_dimension_2d;
        let size = [area.x, area.y].map(|s| ((s * scale) as u32).clamp(8, limit));
        let gpu = resources.entry::<Gpu>().or_insert_with(|| Gpu::new(device, self.format));
        gpu.update(device, queue, &self.scene, size);
        let Some(current) = &mut gpu.current else { return Vec::new() };
        let part = (current.frames as f32 - CLEAN.0) / (CLEAN.1 - CLEAN.0);
        let clean = if self.part < LEAST_PART { 0.0 } else { part.clamp(0.0, 1.0) };
        let corner = self.scene.camera.area.min * screen.pixels_per_point;
        let place = [corner.x, corner.y, area.x.max(1.0), area.y.max(1.0)];
        let uniforms = self.scene.uniforms(size, current.frames, self.pointed, clean, place);
        queue.write_buffer(&gpu.uniforms, 0, bytemuck::cast_slice(&uniforms));
        if current.is_moving {
            // The next scene is probably different, so the first ray waits for one equal frame.
            current.is_moving = false;
        } else if current.frames < FRAMES {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("stage"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &current.sum,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_pipeline(&gpu.trace);
            pass.set_bind_group(0, &current.stage, &[]);
            // The new frame has the weight 1/n, so the picture is always the mean.
            let weight = 1.0 / f64::from(current.frames + 1);
            pass.set_blend_constant(wgpu::Color { r: weight, g: weight, b: weight, a: weight });
            pass.draw(0..3, 0..1);
            current.frames += 1;
        }
        self.done.store(current.frames, Ordering::Relaxed);
        Vec::new()
    }

    fn paint(
        &self,
        _: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(gpu) = resources.get::<Gpu>() else { return };
        let Some(current) = &gpu.current else { return };
        pass.set_pipeline(&gpu.show);
        pass.set_bind_group(0, &current.stage, &[]);
        pass.set_bind_group(1, &current.picture, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn texture(
    device: &wgpu::Device,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("stage"),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

impl Gpu {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("stage.wgsl"));
        let layout = |types: [wgpu::BindingType; 2]| {
            let entries = [0, 1].map(|i| wgpu::BindGroupLayoutEntry {
                binding: i as u32,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: types[i],
                count: None,
            });
            let layout = wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries };
            device.create_bind_group_layout(&layout)
        };
        let picture = |filterable| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let stage_layout = layout([uniform, picture(false)]);
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let picture_layout = layout([picture(true), sampler]);
        let make = |name: &str, target, blend| {
            let groups = [Some(&stage_layout), Some(&picture_layout)];
            let count = if name == "trace" { 1 } else { 2 };
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &groups[..count],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("screen_vertex"),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(&format!("{name}_fragment")),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let mean = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        Self {
            trace: make("trace", SUM, wgpu::BlendState { color: mean, alpha: mean }),
            show: make("show", format, wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stage"),
                size: (UNIFORMS * 4) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            stage_layout,
            picture_layout,
            current: None,
        }
    }

    /// Starts a new picture when the scene or the size is new.
    fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        size: [u32; 2],
    ) {
        let grid = [scene.columns as u32, scene.rows as u32];
        let fits = self.current.as_ref().is_some_and(|c| {
            c.size == size && [c.scene.columns, c.scene.rows] == [scene.columns, scene.rows]
        });
        if !fits {
            let cells = texture(device, grid, CELLS, wgpu::TextureUsages::COPY_DST);
            let sum = texture(device, size, SUM, wgpu::TextureUsages::RENDER_ATTACHMENT);
            let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
            let (cells_view, sum) = (view(&cells), view(&sum));
            let bind = |layout, entries: [wgpu::BindingResource<'_>; 2]| {
                let [a, b] = entries;
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: a },
                        wgpu::BindGroupEntry { binding: 1, resource: b },
                    ],
                })
            };
            let stage = [
                self.uniforms.as_entire_binding(),
                wgpu::BindingResource::TextureView(&cells_view),
            ];
            let picture = [
                wgpu::BindingResource::TextureView(&sum),
                wgpu::BindingResource::Sampler(&self.sampler),
            ];
            self.current = Some(Current {
                stage: bind(&self.stage_layout, stage),
                picture: bind(&self.picture_layout, picture),
                scene: scene.clone(),
                size,
                sum,
                cells,
                frames: 0,
                is_moving: true,
            });
        }
        let Some(current) = &mut self.current else { return };
        if !fits || current.scene.cells != scene.cells {
            queue.write_texture(
                current.cells.as_image_copy(),
                bytemuck::cast_slice(&scene.cells),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(grid[0] * 16),
                    rows_per_image: None,
                },
                wgpu::Extent3d { width: grid[0], height: grid[1], depth_or_array_layers: 1 },
            );
        }
        if current.scene != *scene {
            current.scene = scene.clone();
            current.frames = 0;
            current.is_moving = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_slow_computer_draws_fewer_pixels() {
        let after = |times: &[f32]| {
            let start = Pace { slow: 0, part: 1.0 };
            times.iter().fold(start, |pace, time| pace.after(*time)).part
        };
        assert_eq!(after(&[0.016, 0.2, 0.2, 0.016, 0.2, 0.2, 0.2, 0.016]), 1.0);
        assert!(after(&[0.08; 6]) < 0.7);
        assert_eq!(after(&[0.08; 90]), 0.1);
    }
}
