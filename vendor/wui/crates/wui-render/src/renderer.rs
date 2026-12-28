use wui_scene::{Color, ImageId, Primitive, Rect, Scene};

use crate::curves::{CurveCache, GrowingBuffer};
use crate::gpu::{Gpu, WindowSurface};
use crate::textures::TextureCache;

const KIND_QUAD: u32 = 0;
const KIND_SHADOW: u32 = 1;
const KIND_OUTLINE: u32 = 2;
const KIND_IMAGE: u32 = 3;
const KIND_DOTS: u32 = 4;
const KIND_GRADIENT: u32 = 5;

/// One primitive as the shader sees it, in physical pixels. The meaning of the fields depends on the kind.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    rect: [f32; 4],
    color: [f32; 4],
    /// Border color or outline bounds.
    extra: [f32; 4],
    a: [f32; 4],
    b: [f32; 4],
    /// Kind and clip, first curve, first band, band layout.
    data: [u32; 4],
}

const _: () = assert!(size_of::<Instance>() == 96);

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ClipData {
    rect: [f32; 4],
    /// Order is top-left, top-right, bottom-right, bottom-left.
    radii: [f32; 4],
}

const _: () = assert!(size_of::<ClipData>() == 32);

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    viewport: [f32; 2],
    padding: [f32; 2],
}

const _: () = assert!(size_of::<Globals>() == 16);

/// What drawing one frame took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Primitives drawn.
    pub instances: u32,
    /// Draw calls; more than one only when there are pictures.
    pub draw_calls: u32,
}

/// Consecutive instances using the same picture.
#[derive(Debug, Clone, Copy)]
struct Batch {
    end: u32,
    image: Option<ImageId>,
}

/// Draws scenes. Keeps glyph curves and pictures on the GPU between frames.
#[derive(Debug)]
pub struct Renderer {
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    curves: CurveCache,
    textures: TextureCache,
    instances: GrowingBuffer<Instance>,
    clips: GrowingBuffer<ClipData>,
    batches: Vec<Batch>,
}

impl Renderer {
    /// Creates a renderer for targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(shader());
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wui scene layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1),
                storage(2),
                storage(3),
            ],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wui globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let textures = TextureCache::new(gpu);
        let curves = CurveCache::new(gpu);
        let clips = GrowingBuffer::new(gpu, "wui clips", 256);
        let instances = GrowingBuffer::new(gpu, "wui instances", 8192);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wui pipeline layout"),
            bind_group_layouts: &[Some(&layout), Some(&textures.layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wui pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Uint32x4,
                    ],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let group = bind(gpu, &layout, &globals, &clips, &curves);
        Self {
            format,
            pipeline,
            layout,
            group,
            globals,
            curves,
            textures,
            instances,
            clips,
            batches: Vec::new(),
        }
    }

    /// Creates a renderer for [`snapshot`](Self::snapshot) only.
    pub fn headless(gpu: &Gpu) -> Self {
        Self::new(gpu, wgpu::TextureFormat::Bgra8Unorm)
    }

    /// Format of the targets this renderer draws into.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Draws into a window; `None` when the window cannot show a frame now and should be drawn again later.
    ///
    /// `before_present` runs right before the frame is handed to the system.
    pub fn draw_to_window(
        &mut self,
        gpu: &Gpu,
        surface: &WindowSurface,
        scene: &Scene,
        before_present: impl FnOnce(),
    ) -> Option<FrameStats> {
        let texture = surface.acquire(gpu)?;
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wui frame"),
        });
        let stats = self.encode(gpu, scene, &mut encoder, &view, surface.size());
        gpu.queue.submit([encoder.finish()]);
        before_present();
        gpu.queue.present(texture);
        Some(stats)
    }

    pub(crate) fn encode(
        &mut self,
        gpu: &Gpu,
        scene: &Scene,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        (width, height): (u32, u32),
    ) -> FrameStats {
        self.prepare(gpu, scene, (width, height));
        let [r, g, b, a] = scene.background().premultiplied().map(f64::from);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wui scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..wgpu::RenderPassDescriptor::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_vertex_buffer(0, self.instances.buffer().slice(..));
        let mut start = 0;
        let mut stats = FrameStats::default();
        for batch in &self.batches {
            if batch.end == start {
                continue;
            }
            pass.set_bind_group(1, self.textures.group(batch.image), &[]);
            pass.draw(0..4, start..batch.end);
            stats.draw_calls += 1;
            start = batch.end;
        }
        stats.instances = start;
        stats
    }

    #[expect(clippy::cast_precision_loss, reason = "window sizes are small")]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "far fewer than 2^32 primitives fit in memory"
    )]
    fn prepare(&mut self, gpu: &Gpu, scene: &Scene, (width, height): (u32, u32)) {
        // HOT PATH: runs for every primitive in every frame.
        self.curves.begin_frame();
        self.textures.begin_frame();
        self.instances.clear();
        self.clips.clear();
        self.batches.clear();
        let scale = scene.scale().0;
        self.clips.data().extend(scene.clips().iter().map(|clip| ClipData {
            rect: scaled(&clip.rect, scale),
            radii: [
                clip.radii.top_left * scale,
                clip.radii.top_right * scale,
                clip.radii.bottom_right * scale,
                clip.radii.bottom_left * scale,
            ],
        }));
        let mut image = None;
        for (clip, primitive) in scene.primitives() {
            let clip = clip.0 << 8;
            let instance = match primitive {
                Primitive::Quad(quad) => Instance {
                    rect: scaled(&quad.rect, scale),
                    color: quad.background.premultiplied(),
                    extra: quad.border_color.premultiplied(),
                    a: [
                        quad.radii.top_left * scale,
                        quad.radii.top_right * scale,
                        quad.radii.bottom_right * scale,
                        quad.radii.bottom_left * scale,
                    ],
                    b: [
                        quad.border.top * scale,
                        quad.border.right * scale,
                        quad.border.bottom * scale,
                        quad.border.left * scale,
                    ],
                    data: [KIND_QUAD | clip, 0, 0, 0],
                },
                Primitive::Gradient(gradient) => {
                    let (sin, cos) = gradient.angle.to_radians().sin_cos();
                    Instance {
                        rect: scaled(&gradient.rect, scale),
                        color: gradient.colors[0].premultiplied(),
                        extra: gradient.colors[1].premultiplied(),
                        a: [
                            gradient.radii.top_left * scale,
                            gradient.radii.top_right * scale,
                            gradient.radii.bottom_right * scale,
                            gradient.radii.bottom_left * scale,
                        ],
                        b: [sin, -cos, gradient.range[0], gradient.range[1]],
                        data: [KIND_GRADIENT | clip, 0, 0, 0],
                    }
                }
                Primitive::Shadow(shadow) => Instance {
                    rect: scaled(&shadow.rect, scale),
                    color: shadow.color.premultiplied(),
                    // The standard deviation is half of the CSS blur radius.
                    a: [shadow.radius * scale, shadow.blur * scale * 0.5, 0.0, 0.0],
                    data: [KIND_SHADOW | clip, 0, 0, 0],
                    ..Instance::default()
                },
                Primitive::Shape(shape) => {
                    let slot = self.curves.slot(&shape.outline);
                    let bounds = shape.outline.bounds();
                    let unit = shape.scale * scale;
                    let origin = [shape.origin.x * scale, shape.origin.y * scale];
                    Instance {
                        rect: [
                            origin[0] + bounds.x * unit,
                            origin[1] + bounds.y * unit,
                            bounds.width * unit,
                            bounds.height * unit,
                        ],
                        color: shape.color.premultiplied(),
                        extra: [bounds.x, bounds.y, bounds.width, bounds.height],
                        a: [origin[0], origin[1], 1.0 / unit, shape.embolden],
                        data: [KIND_OUTLINE | clip, slot.curves, slot.bands, slot.layout],
                        ..Instance::default()
                    }
                }
                Primitive::Image(picture) => {
                    self.textures.prepare(gpu, &picture.image);
                    let id = Some(picture.image.id());
                    if id != image {
                        self.batches.push(Batch {
                            end: self.instances.data().len() as u32,
                            image,
                        });
                        image = id;
                    }
                    Instance {
                        rect: scaled(&picture.rect, scale),
                        color: Color::WHITE.opacity(picture.opacity).premultiplied(),
                        a: [picture.radius * scale, 0.0, 0.0, 0.0],
                        data: [KIND_IMAGE | clip, 0, 0, 0],
                        ..Instance::default()
                    }
                }
                Primitive::DotGrid(grid) => Instance {
                    rect: scaled(&grid.rect, scale),
                    color: grid.color.premultiplied(),
                    a: [
                        grid.origin.x * scale,
                        grid.origin.y * scale,
                        grid.spacing * scale,
                        grid.radius * scale,
                    ],
                    data: [KIND_DOTS | clip, 0, 0, 0],
                    ..Instance::default()
                },
                other => {
                    debug_assert!(false, "unknown primitive {other:?}");
                    continue;
                }
            };
            self.instances.data().push(instance);
        }
        self.batches.push(Batch {
            end: self.instances.data().len() as u32,
            image,
        });
        gpu.queue.write_buffer(
            &self.globals,
            0,
            bytemuck::bytes_of(&Globals {
                viewport: [width as f32, height as f32],
                padding: [0.0; 2],
            }),
        );
        self.instances.upload(gpu);
        let replaced = [
            self.clips.upload(gpu),
            self.curves.points.upload(gpu),
            self.curves.bands.upload(gpu),
        ];
        if replaced.contains(&true) {
            self.group = bind(gpu, &self.layout, &self.globals, &self.clips, &self.curves);
        }
    }
}

fn shader() -> wgpu::ShaderModuleDescriptor<'static> {
    wgpu::ShaderModuleDescriptor {
        label: Some("wui shader"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(include_str!("shaders/slug.wgsl"), include_str!("shaders/scene.wgsl")).into(),
        ),
    }
}

fn scaled(rect: &Rect, scale: f32) -> [f32; 4] {
    [rect.x * scale, rect.y * scale, rect.width * scale, rect.height * scale]
}

fn bind(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    clips: &GrowingBuffer<ClipData>,
    curves: &CurveCache,
) -> wgpu::BindGroup {
    let buffers = [globals, clips.buffer(), curves.points.buffer(), curves.bands.buffer()];
    let mut entries = Vec::with_capacity(buffers.len());
    for (binding, buffer) in (0..).zip(buffers) {
        entries.push(wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        });
    }
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wui scene"),
        layout,
        entries: &entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiles_without_messages() {
        let Ok(gpu) = Gpu::headless() else { return };
        let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = gpu.device.create_shader_module(shader());
        let info = pollster::block_on(module.get_compilation_info());
        assert!(info.messages.is_empty(), "{:#?}", info.messages);
        assert!(pollster::block_on(scope.pop()).is_none());
    }
}
