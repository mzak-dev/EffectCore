use std::time::Instant;

use color_eyre::eyre::{Result, WrapErr, eyre};
use effectcore_core::Settings;
use effectcore_protocol::{Camera, EngineState, FrameHeader};
use glam::Vec3;

use crate::gpu::{Budget, Gpu};
use crate::particles::Particle;
use crate::solver::{AMBIENT, Grid, Picture, read_buffer};
use crate::work::Stats;

/// Cells along each side of the coarse grid with the light.
pub(crate) const LIGHT_GRID: u32 = 64;
/// Large sources of light along each side, which stand for the fire.
const EMBERS: u32 = 12;
/// Cells along each side of the grid with the light of the fire.
const FIRE_GRID: u32 = 32;
/// Cells and pixels one workgroup covers in the direction in which the work is split.
const LIGHT_GROUP: u32 = 4;
const PICTURE_GROUP: u32 = 8;

/// Side of the cube in meters for which the camera and the density of the smoke are made. In other boxes both change
/// along, so that an effect looks the same when all of it gets larger.
pub(crate) const USUAL_SIDE: f32 = 4.0;
/// Height the camera looks at, as a part of the box.
const MIDDLE: f32 = 0.4375;
/// Particles one workgroup draws.
const SPLAT_GROUP: u32 = 64;
/// Half of the vertical field of view, as a tangent.
const HALF_VIEW: f32 = 0.4;
/// The camera stays above the ground.
const LOWEST_CAMERA: f32 = 0.05;

/// The part of the view that fills the picture, and what is behind the effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Lens {
    /// The middle; the whole view reaches from -1 to 1.
    pub(crate) middle: [f32; 2],
    /// Half of its size.
    pub(crate) half: f32,
    /// Without the ground, and with alpha that is not multiplied into the colors.
    pub(crate) is_transparent: bool,
    /// Whether sparks and clods are drawn.
    pub(crate) has_particles: bool,
}

impl Default for Lens {
    fn default() -> Self {
        Self {
            middle: [0.0; 2],
            half: 1.0,
            is_transparent: false,
            has_particles: true,
        }
    }
}

/// The same as `Scene` in `scene.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SceneUniform {
    camera_position: [f32; 4],
    camera_right: [f32; 4],
    camera_up: [f32; 4],
    camera_forward: [f32; 4],
    light_direction: [f32; 4],
    box_min: [f32; 4],
    box_size: [f32; 4],
    picture_size: [f32; 2],
    density: f32,
    exposure: f32,
    first_group: u32,
    fire: f32,
    fire_shift: f32,
    ambient: f32,
    sun: f32,
    sky: f32,
    brightness: f32,
    thinness: f32,
    has_grass: u32,
    particle_count: u32,
    magnification: f32,
    is_transparent: u32,
    lens: [f32; 4],
}

const _: () = assert!(size_of::<SceneUniform>() == 192);

impl SceneUniform {
    fn new(state: &EngineState, lens: &Lens, settings: &Settings, grid: &Grid, particle_count: u32) -> Self {
        let (width, height) = state.frame_size();
        let sides = Vec3::from(grid.size());
        let usual = |side: f32| side / USUAL_SIDE;
        let [position, right, up, forward] = camera_frame(&state.camera, sides);
        let aspect = width as f32 / height as f32;
        let (sin, cos) = settings.light.angle.sin_cos();
        let (height_sin, height_cos) = settings.light.height.sin_cos();
        let light = Vec3::new(cos * height_cos, height_sin, sin * height_cos);
        let wide = |vector: Vec3| vector.extend(0.0).to_array();
        Self {
            camera_position: wide(position),
            camera_right: wide(right * HALF_VIEW * aspect),
            camera_up: wide(up * HALF_VIEW),
            camera_forward: wide(forward),
            light_direction: wide(light),
            box_min: wide(Vec3::new(sides.x * -0.5, 0.0, sides.z * -0.5)),
            box_size: wide(sides),
            picture_size: [width as f32, height as f32],
            density: settings.render.density,
            exposure: settings.render.exposure,
            first_group: 0,
            fire: settings.render.fire,
            fire_shift: settings.render.fire_shift,
            ambient: AMBIENT,
            sun: settings.light.sun,
            sky: settings.light.sky,
            brightness: settings.render.brightness,
            thinness: 1.0 / usual(sides.element_product().cbrt()),
            has_grass: u32::from(settings.render.has_grass),
            particle_count,
            magnification: settings.render.magnification,
            is_transparent: u32::from(lens.is_transparent),
            lens: [lens.middle[0], lens.middle[1], lens.half, 0.0],
        }
    }
}

/// Position of the camera, and the directions to the right, up and forward.
fn camera_frame(camera: &Camera, sides: Vec3) -> [Vec3; 4] {
    let middle = Vec3::new(0.0, sides.y * MIDDLE, 0.0);
    let position = camera_position(camera, middle, view_scale(sides));
    let forward = (middle - position).normalize_or(Vec3::NEG_Z);
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    [position, right, right.cross(forward), forward]
}

/// Where the place of the effect on the ground is in a square picture, from the top left corner at 0 to the bottom
/// right one at 1, and how many meters of the simulation the picture is wide there.
pub(crate) fn place_of_effect(camera: &Camera, lens: &Lens, sides: Vec3) -> ([f32; 2], f32) {
    let [position, right, up, forward] = camera_frame(camera, sides);
    let depth = (-position).dot(forward).max(1.0e-3) * HALF_VIEW;
    let across = |axis: Vec3, middle: f32| ((-position).dot(axis) / depth - middle) / lens.half;
    let place = [
        0.5 + across(right, lens.middle[0]) * 0.5,
        0.5 - across(up, lens.middle[1]) * 0.5,
    ];
    (place, 2.0 * depth * lens.half)
}

/// How much farther away the camera is than from the usual cube.
pub(crate) fn view_scale(sides: Vec3) -> f32 {
    sides.element_product().cbrt().max(sides.y) / USUAL_SIDE
}

fn camera_position(camera: &Camera, middle: Vec3, scale: f32) -> Vec3 {
    let (yaw_sin, yaw_cos) = camera.yaw.sin_cos();
    let (pitch_sin, pitch_cos) = camera.pitch.sin_cos();
    let mut position =
        middle + Vec3::new(yaw_sin * pitch_cos, pitch_sin, yaw_cos * pitch_cos) * camera.distance * scale;
    position.y = position.y.max(LOWEST_CAMERA);
    position
}

/// The volume that is drawn.
#[derive(Debug)]
struct Shown {
    grid: Grid,
    group: wgpu::BindGroup,
}

/// Buffers that depend on the size of the picture.
#[derive(Debug)]
struct Target {
    size: (u32, u32),
    pixels: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// Color and cover of the particles for every pixel.
    splats: wgpu::Buffer,
    group: wgpu::BindGroup,
}

/// Draws the smoke. Everything stays on the GPU except for the finished pixels.
#[derive(Debug)]
pub(crate) struct Renderer {
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    scene_layout: wgpu::BindGroupLayout,
    /// What is drawn, and its size.
    volume: Option<Shown>,
    /// What the next pictures show.
    pub(crate) lens: Lens,
    light: Coarse,
    embers: Coarse,
    firelight: Coarse,
    /// The settings the light grid was made for.
    lit: Option<[f32; 5]>,
    picture_pipeline: wgpu::ComputePipeline,
    picture_budget: Budget,
    splat_pipeline: wgpu::ComputePipeline,
    splat_budget: Budget,
    /// Stands for the dust where there is none.
    no_dust: wgpu::TextureView,
    target: Option<Target>,
    frames: u64,
}

impl Renderer {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene uniform"),
            size: size_of::<SceneUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smooth sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });

        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene layout"),
            entries: &[
                layout_entry(0, uniform_binding()),
                layout_entry(1, volume_binding()),
                layout_entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                layout_entry(3, volume_binding()),
            ],
        });
        let light = Coarse::new(
            device,
            "light",
            concat!(include_str!("shaders/scene.wgsl"), include_str!("shaders/light.wgsl")),
            LIGHT_GRID,
            &scene_layout,
            None,
        );
        let embers = Coarse::new(
            device,
            "embers",
            concat!(include_str!("shaders/scene.wgsl"), include_str!("shaders/embers.wgsl")),
            EMBERS,
            &scene_layout,
            None,
        );
        let firelight = Coarse::new(
            device,
            "firelight",
            concat!(
                include_str!("shaders/scene.wgsl"),
                include_str!("shaders/firelight.wgsl")
            ),
            FIRE_GRID,
            &scene_layout,
            Some(&embers.view),
        );

        let picture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("picture layout"),
            entries: &[
                layout_entry(0, volume_binding()),
                layout_entry(1, storage_binding()),
                layout_entry(2, volume_binding()),
                layout_entry(3, storage_binding()),
            ],
        });
        let splat_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("splat layout"),
            entries: &[
                layout_entry(0, volume_binding()),
                layout_entry(1, storage_binding()),
                layout_entry(2, volume_binding()),
                layout_entry(3, storage_binding()),
            ],
        });
        let splat_pipeline = pipeline(
            device,
            "splat",
            concat!(
                include_str!("shaders/scene.wgsl"),
                include_str!("shaders/shading.wgsl"),
                include_str!("shaders/splat.wgsl")
            ),
            &[&scene_layout, &splat_layout],
        );
        let no_dust = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no dust"),
                size: cube(1),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let picture_pipeline = pipeline(
            device,
            "picture",
            concat!(
                include_str!("shaders/scene.wgsl"),
                include_str!("shaders/shading.wgsl"),
                include_str!("shaders/picture.wgsl")
            ),
            &[&scene_layout, &picture_layout],
        );

        Self {
            uniform,
            sampler,
            scene_layout,
            volume: None,
            lens: Lens::default(),
            light,
            embers,
            firelight,
            lit: None,
            picture_pipeline,
            picture_budget: Budget::new(),
            splat_pipeline,
            splat_budget: Budget::new(),
            no_dust,
            target: None,
            frames: 0,
        }
    }

    /// Draws this frame of the simulation from now on.
    pub(crate) fn show(&mut self, gpu: &Gpu, picture: &Picture, grid: &Grid) {
        self.lit = None;
        let view = |texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor::default());
        let matter = view(&picture.matter);
        let dust = picture.dust.as_ref().map(view);
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: &self.scene_layout,
            entries: &[
                bind(0, self.uniform.as_entire_binding()),
                bind(1, wgpu::BindingResource::TextureView(&matter)),
                bind(2, wgpu::BindingResource::Sampler(&self.sampler)),
                bind(
                    3,
                    wgpu::BindingResource::TextureView(dust.as_ref().unwrap_or(&self.no_dust)),
                ),
            ],
        });
        self.volume = Some(Shown { grid: *grid, group });
    }

    /// Draws what was [shown](Self::show) last and copies the RGBA pixels to the start of `output`.
    ///
    /// `beat` is called all the time while the GPU works.
    pub(crate) fn render(
        &mut self,
        gpu: &Gpu,
        state: &EngineState,
        settings: &Settings,
        particles: &[Particle],
        output: &mut [u8],
        beat: &mut dyn FnMut(),
    ) -> Result<FrameHeader> {
        let started = Instant::now();
        let particles = if self.lens.has_particles { particles } else { &[] };
        let mut stats = Stats::default();
        let volume = self.volume.as_ref().ok_or_else(|| eyre!("there is nothing to draw"))?;
        let count = u32::try_from(particles.len()).wrap_err("too many particles")?;
        let mut uniform = SceneUniform::new(state, &self.lens, settings, &volume.grid, count);
        let (width, height) = state.frame_size();

        let look = [
            settings.render.density,
            settings.light.angle,
            settings.light.height,
            settings.render.fire,
            settings.render.fire_shift,
        ];
        if self.lit != Some(look) {
            for grid in [&mut self.light, &mut self.embers, &mut self.firelight] {
                grid.fill(gpu, &volume.group, &self.uniform, &mut uniform, &mut stats, beat)?;
            }
            self.lit = Some(look);
        }

        if self.target.as_ref().is_none_or(|target| target.size != (width, height)) {
            self.target = Some(self.create_target(gpu, (width, height)));
        }
        let target = self.target.as_ref().ok_or_else(|| eyre!("the target was just made"))?;
        if !particles.is_empty() {
            let group = self.prepare_splats(gpu, target, particles, &mut stats, beat)?;
            let pass = Pass {
                label: "splat",
                pipeline: &self.splat_pipeline,
                groups: [&volume.group, &group],
                across: [1, 1],
                splits_depth: false,
            };
            let groups = count.div_ceil(SPLAT_GROUP);
            pass.run(
                gpu,
                &self.uniform,
                &mut uniform,
                groups,
                &mut self.splat_budget,
                &mut stats,
                beat,
            )?;
        }
        let pass = Pass {
            label: "picture",
            pipeline: &self.picture_pipeline,
            groups: [&volume.group, &target.group],
            across: [width.div_ceil(PICTURE_GROUP), 1],
            splits_depth: false,
        };
        let rows = height.div_ceil(PICTURE_GROUP);
        pass.run(
            gpu,
            &self.uniform,
            &mut uniform,
            rows,
            &mut self.picture_budget,
            &mut stats,
            beat,
        )?;

        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("copy pixels"),
        });
        encoder.copy_buffer_to_buffer(&target.pixels, 0, &target.readback, 0, target.pixels.size());
        stats.record(gpu.run(encoder, beat)?);
        read_buffer(gpu, &target.readback, output)?;

        self.frames += 1;
        Ok(FrameHeader {
            number: self.frames,
            sequence: state.sequence,
            width,
            height,
            grid_size: volume.grid.cells,
            submissions: stats.submissions,
            total_ms: started.elapsed().as_secs_f32() * 1000.0,
            longest_submission_ms: stats.longest.as_secs_f32() * 1000.0,
            gpu_ms: stats.sum.as_secs_f32() * 1000.0,
            ..FrameHeader::default()
        })
    }

    /// Empties the pixels of the particles and hands the particles over.
    fn prepare_splats(
        &self,
        gpu: &Gpu,
        target: &Target,
        particles: &[Particle],
        stats: &mut Stats,
        beat: &mut dyn FnMut(),
    ) -> Result<wgpu::BindGroup> {
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles"),
            size: size_of_val(particles) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(particles));
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("empty splats"),
        });
        encoder.clear_buffer(&target.splats, 0, None);
        stats.record(gpu.run(encoder, beat)?);
        Ok(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("splat"),
            layout: &self.splat_pipeline.get_bind_group_layout(1),
            entries: &[
                bind(0, wgpu::BindingResource::TextureView(&self.light.view)),
                bind(1, buffer.as_entire_binding()),
                bind(2, wgpu::BindingResource::TextureView(&self.firelight.view)),
                bind(3, target.splats.as_entire_binding()),
            ],
        }))
    }

    fn create_target(&self, gpu: &Gpu, (width, height): (u32, u32)) -> Target {
        let buffer = |label, bytes, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(width) * u64::from(height) * bytes,
                usage,
                mapped_at_creation: false,
            })
        };
        let pixels = buffer("pixels", 4, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let splats = buffer("splats", 16, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let readback = buffer(
            "readback",
            4,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("picture"),
            layout: &self.picture_pipeline.get_bind_group_layout(1),
            entries: &[
                bind(0, wgpu::BindingResource::TextureView(&self.light.view)),
                bind(1, pixels.as_entire_binding()),
                bind(2, wgpu::BindingResource::TextureView(&self.firelight.view)),
                bind(3, splats.as_entire_binding()),
            ],
        });
        Target {
            size: (width, height),
            pixels,
            readback,
            splats,
            group,
        }
    }
}

/// A coarse grid over the whole box, filled by a shader of the same name.
#[derive(Debug)]
struct Coarse {
    name: &'static str,
    size: u32,
    view: wgpu::TextureView,
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    budget: Budget,
}

impl Coarse {
    fn new(
        device: &wgpu::Device,
        name: &'static str,
        source: &'static str,
        size: u32,
        scene_layout: &wgpu::BindGroupLayout,
        input: Option<&wgpu::TextureView>,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(name),
            size: cube(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let output = wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension: wgpu::TextureViewDimension::D3,
        };
        let mut slots = vec![layout_entry(0, output)];
        let mut entries = vec![bind(0, wgpu::BindingResource::TextureView(&view))];
        if let Some(input) = input {
            slots.push(layout_entry(1, volume_binding()));
            entries.push(bind(1, wgpu::BindingResource::TextureView(input)));
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(name),
            entries: &slots,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(name),
            layout: &layout,
            entries: &entries,
        });
        Self {
            name,
            size,
            view,
            pipeline: pipeline(device, name, source, &[scene_layout, &layout]),
            group,
            budget: Budget::new(),
        }
    }

    fn fill(
        &mut self,
        gpu: &Gpu,
        scene: &wgpu::BindGroup,
        buffer: &wgpu::Buffer,
        uniform: &mut SceneUniform,
        stats: &mut Stats,
        beat: &mut dyn FnMut(),
    ) -> Result<()> {
        let groups = self.size / LIGHT_GROUP;
        let pass = Pass {
            label: self.name,
            pipeline: &self.pipeline,
            groups: [scene, &self.group],
            across: [groups; 2],
            splits_depth: true,
        };
        pass.run(gpu, buffer, uniform, groups, &mut self.budget, stats, beat)
    }
}

/// A compute shader whose work is given to the GPU in pieces.
struct Pass<'frame> {
    label: &'static str,
    pipeline: &'frame wgpu::ComputePipeline,
    groups: [&'frame wgpu::BindGroup; 2],
    /// Workgroups in the directions that are not split.
    across: [u32; 2],
    /// Whether the pieces are layers of a volume instead of rows of a picture.
    splits_depth: bool,
}

impl Pass<'_> {
    #[expect(
        clippy::too_many_arguments,
        reason = "the parts of the renderer it borrows separately"
    )]
    fn run(
        &self,
        gpu: &Gpu,
        buffer: &wgpu::Buffer,
        uniform: &mut SceneUniform,
        total: u32,
        budget: &mut Budget,
        stats: &mut Stats,
        beat: &mut dyn FnMut(),
    ) -> Result<()> {
        let mut done = 0;
        while done < total {
            let count = budget.next(total - done);
            uniform.first_group = done;
            gpu.queue.write_buffer(buffer, 0, bytemuck::bytes_of(uniform));
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some(self.label),
            });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(self.label),
                    timestamp_writes: None,
                });
                pass.set_pipeline(self.pipeline);
                pass.set_bind_group(0, self.groups[0], &[]);
                pass.set_bind_group(1, self.groups[1], &[]);
                if self.splits_depth {
                    pass.dispatch_workgroups(self.across[0], self.across[1], count);
                } else {
                    pass.dispatch_workgroups(self.across[0], count, self.across[1]);
                }
            }
            let time = gpu.run(encoder, beat)?;
            budget.record(count, time);
            stats.record(time);
            done += count;
        }
        Ok(())
    }
}

pub(crate) fn cube(side: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: side,
    }
}

pub(crate) fn pipeline(
    device: &wgpu::Device,
    name: &'static str,
    source: &'static str,
    layouts: &[&wgpu::BindGroupLayout],
) -> wgpu::ComputePipeline {
    let layouts: Vec<_> = layouts.iter().copied().map(Some).collect();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(name),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(name),
        bind_group_layouts: &layouts,
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(name),
        layout: Some(&layout),
        module: &module,
        entry_point: Some(name),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    })
}

pub(crate) fn layout_entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

pub(crate) fn uniform_binding() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

pub(crate) fn storage_binding() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only: false },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

pub(crate) fn volume_binding() -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D3,
        multisampled: false,
    }
}

pub(crate) fn bind(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_never_goes_below_the_ground() {
        let camera = Camera {
            yaw: 0.0,
            pitch: -1.5,
            distance: 20.0,
        };
        assert!(camera_position(&camera, Vec3::Y, 1.0).y >= LOWEST_CAMERA);
    }

    #[test]
    fn the_effect_is_found_again_in_a_part_of_the_view() {
        let camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            distance: 10.0,
        };
        let sides = Vec3::splat(USUAL_SIDE);
        let ([x, y], width) = place_of_effect(&camera, &Lens::default(), sides);
        assert!((x - 0.5).abs() < 1.0e-5 && (width - 8.0).abs() < 1.0e-4);
        // The camera looks 1.75 m above the ground.
        assert!((y - (0.5 + 1.75 / 8.0)).abs() < 1.0e-4);
        let lower = Lens {
            middle: [0.0, -0.4375],
            half: 0.5,
            ..Lens::default()
        };
        let ([_, y], width) = place_of_effect(&camera, &lower, sides);
        assert!((y - 0.5).abs() < 1.0e-4 && (width - 4.0).abs() < 1.0e-4);
    }
}
