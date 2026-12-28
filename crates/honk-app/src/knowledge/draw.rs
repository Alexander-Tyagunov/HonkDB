//! Draws the dots of the graph on the graphics chip.
//!
//! The chip keeps the dots. A selection changes only the table with the look of each part, and a turn
//! only the camera, so the graph moves smoothly with 100,000 notes.

use std::sync::Arc;

use eframe::egui::{PaintCallbackInfo, Painter};
use eframe::egui_wgpu::{Callback, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use wgpu::util::DeviceExt as _;

use crate::scene::{Camera, target_format};

/// Place, size, part, light, place along the part, and a random number.
pub type Dot = [f32; 8];
/// Color, light, reach of the bright color, size, bright light, and one free number.
pub type Look = [f32; 8];

/// The parts in one row of the table.
const ROW: usize = 512;
const UNIFORMS: usize = 16 + 8;
/// The radius of the largest dot, in points of the window.
const LARGEST: f32 = 1.05;

/// What the chip keeps. A new `version` sends it again.
#[derive(Clone)]
pub struct Kept<T> {
    pub version: u64,
    pub all: Arc<Vec<T>>,
}

/// One picture of the graph.
pub struct Frame {
    pub camera: Camera,
    pub progress: f32,
    pub dots: Kept<Dot>,
    pub looks: Kept<Look>,
}

struct Draw {
    frame: Frame,
    format: wgpu::TextureFormat,
}

pub fn paint(painter: &Painter, frame: Frame) {
    let (area, format) = (frame.camera.area, target_format(painter.ctx()));
    painter.add(Callback::new_paint_callback(area, Draw { frame, format }));
}

struct Gpu {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    dots: Option<(u64, wgpu::Buffer, u32)>,
    looks: Option<(u64, wgpu::Texture, wgpu::BindGroup)>,
}

impl CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let gpu = resources.entry::<Gpu>().or_insert_with(|| Gpu::new(device, self.format));
        let Frame { camera, progress, dots, looks } = &self.frame;
        let size = camera.area.size() * screen.pixels_per_point;
        let mut uniforms = [0.0; UNIFORMS];
        uniforms[..16].copy_from_slice(&camera.matrix());
        let scale = size.y / 2.0 / camera.lens;
        uniforms[16..20].copy_from_slice(&[size.x.max(1.0), size.y.max(1.0), scale, *progress]);
        let largest = LARGEST * screen.pixels_per_point;
        uniforms[20..23].copy_from_slice(&[camera.distance - 1.1, camera.distance + 2.2, largest]);
        queue.write_buffer(&gpu.uniforms, 0, bytemuck::cast_slice(&uniforms));
        if gpu.dots.as_ref().is_none_or(|(version, ..)| *version != dots.version) {
            let bytes: &[u8] = bytemuck::cast_slice(&dots.all);
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("knowledge"),
                // A buffer cannot be empty.
                contents: if bytes.is_empty() { &[0; 32] } else { bytes },
                usage: wgpu::BufferUsages::VERTEX,
            });
            gpu.dots = Some((dots.version, buffer, dots.all.len() as u32));
        }
        gpu.send_looks(device, queue, looks);
        Vec::new()
    }

    fn paint(
        &self,
        _: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(gpu) = resources.get::<Gpu>() else { return };
        let (Some((_, dots, count)), Some((.., group))) = (&gpu.dots, &gpu.looks) else { return };
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.set_vertex_buffer(0, dots.slice(..));
        pass.draw(0..6, 0..*count);
    }
}

impl Gpu {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("graph.wgsl"));
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("knowledge"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::VERTEX,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::ShaderStages::VERTEX,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let dot = wgpu::VertexBufferLayout {
            array_stride: size_of::<Dot>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x4],
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("knowledge"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("dot_vertex"),
                buffers: &[Some(dot)],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("dot_fragment"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("knowledge"),
            size: (UNIFORMS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { layout, pipeline, uniforms, dots: None, looks: None }
    }

    fn send_looks(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, looks: &Kept<Look>) {
        if self.looks.as_ref().is_some_and(|(version, ..)| *version == looks.version) {
            return;
        }
        let height = looks.all.len().div_ceil(ROW).max(1) as u32;
        let size = wgpu::Extent3d { width: ROW as u32 * 2, height, depth_or_array_layers: 1 };
        let fits = |(_, texture, _): &(u64, wgpu::Texture, wgpu::BindGroup)| texture.size() == size;
        let (texture, group) = match self.looks.take().filter(fits) {
            Some((_, texture, group)) => (texture, group),
            None => {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("knowledge"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.uniforms.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                    ],
                });
                (texture, group)
            }
        };
        let mut full: Vec<Look> = looks.all.to_vec();
        full.resize(height as usize * ROW, [0.0; 8]);
        queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(&full),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((ROW * size_of::<Look>()) as u32),
                rows_per_image: Some(height),
            },
            size,
        );
        self.looks = Some((looks.version, texture, group));
    }
}
