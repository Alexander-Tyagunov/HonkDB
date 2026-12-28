//! The drawing of the 3D view on the graphics chip.
//!
//! The chip keeps the start and the end of each point. A movement changes only one number for each
//! frame, so 100,000 records move as smoothly as 100.

use std::sync::Arc;

use eframe::egui::{Color32, Context, Id, PaintCallbackInfo, Painter, Pos2, Rect, Rgba, pos2};
use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use wgpu::util::DeviceExt as _;

pub type Vec3 = [f32; 3];

/// Colors with light above 1, so that the glow has something to work with.
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const GLOWS: usize = 3;
/// The numbers of `Scene` in the shader.
const UNIFORMS: usize = 16 + 4 * 5 + 16;
const POINT: usize = 8;
const LINE: usize = 10;

fn format_id() -> Id {
    Id::unique("target format")
}

/// Remembers the format of the window, which the last step of the drawing needs.
pub fn install(ctx: &Context, state: Option<&eframe::egui_wgpu::RenderState>) {
    let format = state.map_or(wgpu::TextureFormat::Rgba8Unorm, |s| s.target_format);
    ctx.data_mut(|d| d.insert_temp(format_id(), format));
}

/// The format of the window.
pub fn target_format(ctx: &Context) -> wgpu::TextureFormat {
    ctx.data(|d| d.get_temp(format_id())).unwrap_or(wgpu::TextureFormat::Rgba8Unorm)
}

/// The points and lines of one layout. A new `version` sends them to the chip.
#[derive(Default)]
pub struct Model {
    pub version: u64,
    /// For each point: start, end, group, and a random number.
    pub points: Vec<[f32; POINT]>,
    /// For each line: start, end, and a color with alpha.
    pub lines: Vec<[f32; LINE]>,
}

/// Everything that can change from frame to frame.
pub struct Frame {
    pub camera: Camera,
    pub progress: f32,
    pub radius: f32,
    pub floor: f32,
    /// The strength of the light on the floor. 0 draws no light.
    pub floor_light: f32,
    pub group: Option<usize>,
    pub pointed: Option<usize>,
    pub is_dark: bool,
    pub fog: Color32,
    pub colors: [Color32; 4],
}

/// Looks at `target` from a distance.
#[derive(Clone, Copy, PartialEq)]
pub struct Camera {
    pub turn: f32,
    pub tilt: f32,
    pub distance: f32,
    pub target: Vec3,
    pub area: Rect,
    /// The tangent of half the angle of view. A small one keeps upright lines upright.
    pub lens: f32,
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Camera {
    /// The tangent of half the angle of view. A small angle keeps far things comparable.
    pub const LENS: f32 = 0.32;

    pub fn eye(&self) -> Vec3 {
        let (.., back) = self.axes();
        [0, 1, 2].map(|i| self.target[i] + back[i] * self.distance)
    }

    /// The start and the direction of the ray through a place on the screen.
    pub fn ray(&self, at: Pos2) -> (Vec3, Vec3) {
        let (right, up, back) = self.axes();
        let from = (at - self.area.center()) / (self.area.height() / 2.0) * self.lens;
        (self.eye(), [0, 1, 2].map(|i| right[i] * from.x - up[i] * from.y - back[i]))
    }

    /// The directions to the right, up, and back to the camera.
    pub fn axes(&self) -> (Vec3, Vec3, Vec3) {
        let ((ts, tc), (ps, pc)) = (self.turn.sin_cos(), self.tilt.sin_cos());
        let right = [tc, 0.0, -ts];
        let back = [ts * pc, ps, tc * pc];
        let up = [-ts * ps, pc, -tc * ps];
        (right, up, back)
    }

    /// The place on the screen and the distance from the camera.
    pub fn project(&self, at: Vec3) -> (Pos2, f32) {
        let (right, up, back) = self.axes();
        let from = [0, 1, 2].map(|i| at[i] - self.target[i]);
        let depth = (self.distance - dot(from, back)).max(0.01);
        let scale = self.area.height() / 2.0 / self.lens / depth;
        let center = self.area.center();
        (pos2(center.x + dot(from, right) * scale, center.y - dot(from, up) * scale), depth)
    }

    /// The size on the screen of a length at a distance.
    pub fn size_at(&self, length: f32, depth: f32) -> f32 {
        length * self.area.height() / 2.0 / self.lens / depth
    }

    /// The matrix from the world to the picture, in columns.
    pub fn matrix(&self) -> [f32; 16] {
        const NEAR: f32 = 0.05;
        const FAR: f32 = 40.0;
        let (right, up, back) = self.axes();
        let y = 1.0 / self.lens;
        let x = y * self.area.height() / self.area.width().max(1.0);
        let shift = [right, up, back].map(|axis| -dot(axis, self.target));
        let view_z = |i: usize| back[i];
        let k = FAR / (NEAR - FAR);
        let mut m = [0.0; 16];
        for i in 0..3 {
            m[i * 4] = right[i] * x;
            m[i * 4 + 1] = up[i] * y;
            m[i * 4 + 2] = view_z(i) * k;
            m[i * 4 + 3] = -view_z(i);
        }
        let z = shift[2] - self.distance;
        m[12] = shift[0] * x;
        m[13] = shift[1] * y;
        m[14] = z * k + NEAR * k;
        m[15] = -z;
        m
    }
}

impl Frame {
    fn uniforms(&self, size: [u32; 2]) -> [f32; UNIFORMS] {
        let mut out = [0.0; UNIFORMS];
        let (right, up, _) = self.camera.axes();
        let index = |i: Option<usize>| i.map_or(-1.0, |i| i as f32);
        out[..16].copy_from_slice(&self.camera.matrix());
        out[16..20].copy_from_slice(&[right[0], right[1], right[2], self.radius]);
        out[20..24].copy_from_slice(&[up[0], up[1], up[2], 0.0]);
        let dark = if self.is_dark { 1.0 } else { 0.0 };
        let state = [self.progress, index(self.group), index(self.pointed), dark];
        out[24..28].copy_from_slice(&state);
        let frame = [size[0] as f32, size[1] as f32, self.floor, self.floor_light];
        out[28..32].copy_from_slice(&frame);
        let fog = Rgba::from(self.fog);
        let near = self.camera.distance - 1.7;
        out[32..36].copy_from_slice(&[fog.r(), fog.g(), fog.b(), near]);
        for (i, color) in self.colors.iter().enumerate() {
            out[36 + i * 4..40 + i * 4].copy_from_slice(&Rgba::from(*color).to_array());
        }
        out
    }
}

/// Draws the model into `rect`.
pub fn paint(painter: &Painter, rect: Rect, model: &Arc<Model>, frame: Frame) {
    let format = target_format(painter.ctx());
    let draw = Draw { rect, model: Arc::clone(model), frame, format };
    painter.add(Callback::new_paint_callback(rect, draw));
}

struct Draw {
    rect: Rect,
    model: Arc<Model>,
    frame: Frame,
    format: wgpu::TextureFormat,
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
        let limit = device.limits().max_texture_dimension_2d;
        let pixels =
            |points: f32| ((points * screen.pixels_per_point).round() as u32).clamp(8, limit);
        let size = [pixels(self.rect.width()), pixels(self.rect.height())];
        let gpu = resources.entry::<Gpu>().or_insert_with(|| Gpu::new(device, self.format));
        gpu.resize(device, size);
        gpu.upload(device, &self.model);
        queue.write_buffer(&gpu.uniforms, 0, bytemuck::cast_slice(&self.frame.uniforms(size)));
        gpu.draw(encoder, self.frame.floor_light > 0.0);
        Vec::new()
    }

    fn paint(
        &self,
        _: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(gpu) = resources.get::<Gpu>() else { return };
        let Some(targets) = &gpu.targets else { return };
        pass.set_pipeline(&gpu.join);
        pass.set_bind_group(0, &gpu.scene, &[]);
        pass.set_bind_group(1, &targets.join, &[]);
        pass.draw(0..3, 0..1);
    }
}

struct Gpu {
    uniforms: wgpu::Buffer,
    scene: wgpu::BindGroup,
    screen_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    dots: wgpu::RenderPipeline,
    pools: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    shrink: wgpu::RenderPipeline,
    join: wgpu::RenderPipeline,
    targets: Option<Targets>,
    model: Option<Uploaded>,
}

/// The pictures between the steps.
struct Targets {
    size: [u32; 2],
    samples: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolved: wgpu::TextureView,
    glows: Vec<wgpu::TextureView>,
    shrinks: Vec<wgpu::BindGroup>,
    join: wgpu::BindGroup,
}

struct Uploaded {
    version: u64,
    points: wgpu::Buffer,
    point_count: u32,
    lines: wgpu::Buffer,
    line_count: u32,
}

/// How the pixels of a pipeline mix with the picture.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mix {
    /// Hides what is behind.
    Solid,
    /// Goes over the picture and does not hide what comes later.
    Over,
    /// One pass over the full picture.
    Replace,
}

impl Gpu {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene"),
            size: (UNIFORMS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let layout = |types: &[wgpu::BindingType]| {
            let entry = |(i, ty): (usize, &wgpu::BindingType)| wgpu::BindGroupLayoutEntry {
                binding: i as u32,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: *ty,
                count: None,
            };
            let entries: Vec<_> = types.iter().enumerate().map(entry).collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &entries,
            })
        };
        let scene_layout = layout(&[uniform]);
        let screen_layout = layout(&[texture, sampler, texture, texture, texture]);
        let scene = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &scene_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let point = wgpu::VertexBufferLayout {
            array_stride: (POINT * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
        };
        let line = wgpu::VertexBufferLayout {
            array_stride: (LINE * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4],
        };
        let make = |name: &str, buffer: Option<&wgpu::VertexBufferLayout<'_>>, mix, target| {
            let groups = [Some(&scene_layout), Some(&screen_layout)];
            let count = if mix == Mix::Replace { 2 } else { 1 };
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &groups[..count],
                immediate_size: 0,
            });
            let stage = if mix == Mix::Replace { "screen" } else { name };
            let blend = (mix == Mix::Over || name == "join")
                .then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
            let depth = wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(mix == Mix::Solid),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(&format!("{stage}_vertex")),
                    buffers: &[buffer.cloned()][..usize::from(buffer.is_some())],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: (mix != Mix::Replace).then_some(depth),
                multisample: wgpu::MultisampleState {
                    count: if mix == Mix::Replace { 1 } else { SAMPLES },
                    mask: !0,
                    alpha_to_coverage_enabled: mix == Mix::Solid,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(&format!("{name}_fragment")),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            dots: make("dot", Some(&point), Mix::Solid, HDR),
            pools: make("pool", Some(&point), Mix::Over, HDR),
            lines: make("line", Some(&line), Mix::Over, HDR),
            shrink: make("shrink", None, Mix::Replace, HDR),
            join: make("join", None, Mix::Replace, format),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            uniforms,
            scene,
            screen_layout,
            targets: None,
            model: None,
        }
    }

    fn resize(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let picture = |size: [u32; 2], sample_count, format| {
            let binding = if sample_count == 1 {
                wgpu::TextureUsages::TEXTURE_BINDING
            } else {
                wgpu::TextureUsages::empty()
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("scene picture"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | binding,
                view_formats: &[],
            });
            texture.create_view(&wgpu::TextureViewDescriptor::default())
        };
        let resolved = picture(size, 1, HDR);
        let glows: Vec<_> = (1..=GLOWS)
            .map(|step| picture(size.map(|s| (s >> (step + 1)).max(1)), 1, HDR))
            .collect();
        // A pass must not read the picture that it writes, so the free places get `resolved`.
        let bind = |near: &wgpu::TextureView, others: [&wgpu::TextureView; GLOWS]| {
            let view = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.screen_layout,
                entries: &[
                    view(0, near),
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    view(2, others[0]),
                    view(3, others[1]),
                    view(4, others[2]),
                ],
            })
        };
        let sources = [&resolved, &glows[0], &glows[1]];
        self.targets = Some(Targets {
            size,
            samples: picture(size, SAMPLES, HDR),
            depth: picture(size, SAMPLES, DEPTH),
            shrinks: sources.map(|source| bind(source, [&resolved; GLOWS])).into(),
            join: bind(&resolved, [&glows[0], &glows[1], &glows[2]]),
            resolved,
            glows,
        });
    }

    fn upload(&mut self, device: &wgpu::Device, model: &Model) {
        if self.model.as_ref().is_some_and(|m| m.version == model.version) {
            return;
        }
        let buffer = |bytes: &[u8]| {
            // A buffer cannot be empty.
            let contents = if bytes.is_empty() { &[0; 64] } else { bytes };
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("model"),
                contents,
                usage: wgpu::BufferUsages::VERTEX,
            })
        };
        self.model = Some(Uploaded {
            version: model.version,
            points: buffer(bytemuck::cast_slice(&model.points)),
            point_count: model.points.len() as u32,
            lines: buffer(bytemuck::cast_slice(&model.lines)),
            line_count: model.lines.len() as u32,
        });
    }

    fn draw(&self, encoder: &mut wgpu::CommandEncoder, has_floor_light: bool) {
        let (Some(targets), Some(model)) = (&self.targets, &self.model) else { return };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.samples,
                    resolve_target: Some(&targets.resolved),
                    ops: wgpu::Operations { load: clear, store: wgpu::StoreOp::Discard },
                    depth_slice: None,
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.scene, &[]);
            pass.set_vertex_buffer(0, model.points.slice(..));
            pass.set_pipeline(&self.dots);
            pass.draw(0..6, 0..model.point_count);
            if has_floor_light {
                pass.set_pipeline(&self.pools);
                pass.draw(0..6, 0..model.point_count);
            }
            pass.set_vertex_buffer(0, model.lines.slice(..));
            pass.set_pipeline(&self.lines);
            pass.draw(0..6, 0..model.line_count);
        }
        for (target, source) in targets.glows.iter().zip(&targets.shrinks) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glow"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations { load: clear, store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.shrink);
            pass.set_bind_group(0, &self.scene, &[]);
            pass.set_bind_group(1, source, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    /// Labels and the pointer use `project`, and the chip uses `matrix`. They must agree.
    #[test]
    fn the_matrix_and_the_projection_agree() {
        let area = Rect::from_min_size(pos2(40.0, 30.0), vec2(900.0, 600.0));
        let camera = Camera {
            turn: 0.7,
            tilt: 0.4,
            distance: 6.0,
            target: [0.1, -0.2, 0.3],
            area,
            lens: 0.2,
        };
        let m = camera.matrix();
        for at in [[0.0, 0.0, 0.0], [1.5, -0.9, 1.0], [-1.2, 0.8, -0.7]] {
            let clip = [0, 1, 2, 3]
                .map(|row| m[row] * at[0] + m[4 + row] * at[1] + m[8 + row] * at[2] + m[12 + row]);
            let x = area.left() + (clip[0] / clip[3] + 1.0) / 2.0 * area.width();
            let y = area.top() + (1.0 - clip[1] / clip[3]) / 2.0 * area.height();
            let (place, depth) = camera.project(at);
            assert!(place.distance(pos2(x, y)) < 0.01, "{place:?} is not {x}, {y}");
            assert!((depth - clip[3]).abs() < 1e-4);
            assert!((0.0..1.0).contains(&(clip[2] / clip[3])));
        }
    }
}
