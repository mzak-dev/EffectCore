//! The simulation of smoke and fire. Everything stays on the GPU; the shaders are in `solver.wgsl`.

use std::time::Duration;

use color_eyre::eyre::{Result, WrapErr, bail, eyre};
use effectcore_core::{Form, MAX_EMITTERS, MAX_FORCES, Settings};

use crate::gpu::Gpu;
use crate::particles::{MAX_TRAILS, Trail};
use crate::renderer::{bind, layout_entry, storage_binding, volume_binding};
use crate::work::{Kernel, PieceUniform, Stats, Workshop};

/// Temperature of the air around in kelvins.
pub(crate) const AMBIENT: f32 = 293.0;
/// Most steps for one frame.
const MOST_SUBSTEPS: u32 = 8;
/// Cells the fastest gas may cross in a step.
const CELLS_PER_STEP: f32 = 4.0;
/// Rounds of the pressure solver in every step. It starts from the last pressure, so that more than two change less
/// than the precision of the velocity.
const CYCLES: u32 = 2;
/// Rounds of smoothing on the way to the coarser levels and on the way back.
const SMOOTHING: u32 = 2;
/// Levels end at this size, where smoothing alone solves everything.
const COARSEST: u32 = 4;
const COARSEST_SMOOTHING: u32 = 4;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct EmitterUniform {
    position: [f32; 4],
    half_size: [f32; 4],
    noise: [f32; 4],
    output: [f32; 4],
    motion: [f32; 4],
    color: [f32; 4],
}

/// The cells of the box with the effect, which stands on the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Grid {
    /// Cells along each side of a cube with as many cells.
    pub(crate) resolution: u32,
    pub(crate) cells: [u32; 3],
    /// Side of a cell in meters.
    pub(crate) cell: f32,
}

impl Grid {
    /// About as many cells as a cube with `resolution` cells along each side, in a box of this size. The height is
    /// rounded so that the cells are cubes.
    pub(crate) fn new(resolution: u32, width: f32, height: f32) -> Self {
        /// Halving works a few times with these.
        const PART: f32 = 16.0;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "cut to a small positive range"
        )]
        let cells = |length: f32| ((length / PART).round() as u32).clamp(1, 32) * 16;
        let across = cells(width / ((width * width * height).cbrt() / resolution as f32));
        let cell = width / across as f32;
        Self {
            resolution,
            cells: [across, cells(height / cell), across],
            cell,
        }
    }

    /// Sides of the box in meters.
    pub(crate) fn size(&self) -> [f32; 3] {
        self.cells.map(|cells| cells as f32 * self.cell)
    }

    fn count(&self) -> u64 {
        self.cells.iter().map(|cells| u64::from(*cells)).product()
    }

    /// The velocities lie on the faces, and there is one face more than there are cells.
    fn faces(&self) -> [u32; 3] {
        self.cells.map(|cells| cells + 1)
    }
}

/// The same as `Frame` in `solver.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    origin: [f32; 4],
    size: [u32; 3],
    emitter_count: u32,
    force_count: u32,
    burns: u32,
    trail_count: u32,
    has_dust: u32,
    cell: f32,
    step: f32,
    time: f32,
    ambient: f32,
    buoyancy: f32,
    vorticity: f32,
    cooling: f32,
    dissipation: f32,
    ignition: f32,
    burn_rate: f32,
    burn_heat: f32,
    oxygen_need: f32,
    soot_yield: f32,
    expansion: f32,
    dust_weight: f32,
    dust_fall: f32,
    ground: [f32; 4],
    ground_threshold: f32,
    dust_fade: f32,
    wind: f32,
    padding: f32,
    forces: [[f32; 4]; MAX_FORCES],
    emitters: [EmitterUniform; MAX_EMITTERS],
    trails: [Trail; MAX_TRAILS],
}

const _: () = assert!(size_of::<FrameUniform>() == 144 + 64 + 768 + 2304);

impl FrameUniform {
    fn new(settings: &Settings, trails: &[Trail], grid: &Grid, has_dust: bool, step: f32, time: f32) -> Self {
        let mut emitters = [EmitterUniform::default(); MAX_EMITTERS];
        // The ones that are off would cost as much as the others.
        let active = || settings.emitters.iter().filter(|emitter| emitter.strength > 0.0);
        for (uniform, emitter) in emitters.iter_mut().zip(active()) {
            let shape = &emitter.shape;
            let [x, y, z] = shape.position;
            let [width, height, depth] = shape.half_size;
            *uniform = EmitterUniform {
                position: [
                    x,
                    y,
                    z,
                    match shape.form {
                        Form::Ball => 0.0,
                        Form::Box => 1.0,
                        Form::Ring => 2.0,
                    },
                ],
                half_size: [width, height, depth, emitter.strength],
                noise: [shape.noise_amount, shape.noise_scale, shape.noise_speed, emitter.spread],
                output: [emitter.smoke, emitter.temperature, emitter.fuel, emitter.lift],
                motion: [
                    emitter.push * emitter.heading.cos(),
                    emitter.push * emitter.heading.sin(),
                    emitter.uneven,
                    emitter.dust,
                ],
                color: with_last(emitter.color, 0.0),
            };
        }
        let mut forces = [[0.0; 4]; MAX_FORCES];
        for (uniform, force) in forces.iter_mut().zip(&settings.forces) {
            *uniform = [force.strength, force.scale, force.speed, 0.0];
        }
        let mut all_trails = [Trail::default(); MAX_TRAILS];
        for (uniform, trail) in all_trails.iter_mut().zip(trails) {
            *uniform = *trail;
        }
        #[expect(clippy::cast_possible_truncation, reason = "at most 48")]
        let count = |len: usize, most: usize| len.min(most) as u32;
        let simulation = &settings.simulation;
        let burning = settings.combustion.as_ref();
        Self {
            origin: [grid.size()[0] * -0.5, 0.0, grid.size()[2] * -0.5, 0.0],
            size: grid.cells,
            emitter_count: count(active().count(), MAX_EMITTERS),
            force_count: count(settings.forces.len(), MAX_FORCES),
            burns: u32::from(burning.is_some()),
            trail_count: count(trails.len(), MAX_TRAILS),
            has_dust: u32::from(has_dust),
            cell: grid.cell,
            step,
            time,
            ambient: AMBIENT,
            buoyancy: simulation.buoyancy,
            vorticity: simulation.vorticity,
            cooling: simulation.cooling,
            dissipation: simulation.dissipation,
            ignition: burning.map_or(0.0, |burning| burning.ignition),
            burn_rate: burning.map_or(0.0, |burning| burning.rate),
            burn_heat: burning.map_or(0.0, |burning| burning.heat),
            oxygen_need: burning.map_or(0.0, |burning| burning.oxygen_need),
            soot_yield: burning.map_or(0.0, |burning| burning.soot_yield),
            expansion: burning.map_or(1.0, |burning| burning.expansion),
            dust_weight: simulation.dust_weight,
            dust_fall: simulation.dust_fall,
            ground: settings
                .ground
                .map_or([0.0; 4], |ground| with_last(ground.color, ground.dust)),
            ground_threshold: settings.ground.map_or(0.0, |ground| ground.threshold),
            dust_fade: simulation.dust_fade,
            wind: simulation.wind,
            padding: 0.0,
            forces,
            emitters,
            trails: all_trails,
        }
    }
}

fn with_last([x, y, z]: [f32; 3], last: f32) -> [f32; 4] {
    [x, y, z, last]
}

/// One size of the pressure solver.
#[derive(Debug)]
struct Level {
    size: [u32; 3],
    pressure: wgpu::Buffer,
    /// What the pressure has to make up for.
    wanted: wgpu::Buffer,
    /// Volume of the gas per mass.
    volume: wgpu::Buffer,
    /// What is left to do.
    #[cfg(test)]
    rest: wgpu::Buffer,
    smooth: wgpu::BindGroup,
    remainder: wgpu::BindGroup,
    /// From this level to the next coarser one.
    coarsen_rest: Option<wgpu::BindGroup>,
    coarsen_volume: Option<wgpu::BindGroup>,
    refine: Option<wgpu::BindGroup>,
}

#[derive(Debug)]
struct Volume {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

#[derive(Debug)]
struct Kernels {
    start_velocity: Kernel,
    start_matter: Kernel,
    move_velocity: Kernel,
    correct_velocity: Kernel,
    move_matter: Kernel,
    correct_matter: Kernel,
    move_dust: Kernel,
    correct_dust: Kernel,
    react: Kernel,
    curl: Kernel,
    push: Kernel,
    divergence: Kernel,
    smooth: Kernel,
    remainder: Kernel,
    coarsen: Kernel,
    refine: Kernel,
    project: Kernel,
    find_fastest: Kernel,
    pack: Kernel,
    mix_pictures: Kernel,
    #[cfg(test)]
    jacobi: Kernel,
}

/// Everything that is needed to go on from a frame.
#[derive(Debug)]
pub(crate) struct Checkpoint {
    pub(crate) frame: u32,
    fastest: f32,
    velocity: wgpu::Texture,
    matter: wgpu::Texture,
    dust: Option<wgpu::Texture>,
    pressure: wgpu::Buffer,
}

/// What a picture needs from a frame.
#[derive(Debug, Clone)]
pub(crate) struct Picture {
    /// Soot and temperature.
    pub(crate) matter: wgpu::Texture,
    /// The color of the dust times its amount, and the amount, all of it as in the shader `pack`.
    pub(crate) dust: Option<wgpu::Texture>,
}

/// Bytes of a [`Checkpoint`].
pub(crate) fn checkpoint_memory(grid: &Grid, has_dust: bool) -> u64 {
    // The faces of the last layer are left out.
    grid.count() * if has_dust { 28 } else { 20 }
}

/// Bytes of a [picture](Solver::picture).
pub(crate) fn picture_memory(grid: &Grid, has_dust: bool) -> u64 {
    grid.count() * if has_dust { 8 } else { 4 }
}

/// How the pressure is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PressureMethod {
    /// On many levels at once.
    Multigrid(u32),
    /// The plain method, with this many rounds.
    #[cfg(test)]
    Jacobi(u32),
}

/// The state of the simulation after some number of frames.
#[derive(Debug)]
pub(crate) struct Solver {
    grid: Grid,
    has_dust: bool,
    /// Frames done since the start.
    frames: u32,
    /// Speed of the fastest gas in meters per second.
    fastest: f32,
    is_stale: bool,
    pub(crate) method: PressureMethod,
    uniform: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    kernels: Kernels,
    /// The first one is the current one, the others are for the next step.
    velocity: [Volume; 3],
    /// Soot, temperature, fuel and oxygen.
    matter: [Volume; 3],
    /// Color times amount, and amount; a single cell each when there is no dust.
    dust: [Volume; 3],
    curl: Volume,
    expansion: wgpu::Buffer,
    dust_picture: wgpu::Buffer,
    levels: Vec<Level>,
    speed: wgpu::Buffer,
    speed_readback: wgpu::Buffer,
    workshop: Workshop,
}

/// Bytes a simulation needs on the graphics card.
pub(crate) fn needed_memory(grid: &Grid, has_dust: bool) -> u64 {
    let cells: u64 = grid.faces().iter().map(|faces| u64::from(*faces)).product();
    // Seven or ten volumes of 8 bytes, the expansion, and four buffers for all levels, which are 8/7 of the finest one.
    cells * (if has_dust { 10 * 8 } else { 7 * 8 } + 4) + cells * 16 * 8 / 7
}

impl Solver {
    /// Makes room for a grid.
    ///
    /// # Errors
    ///
    /// Returns an error when the graphics card has not enough memory.
    pub(crate) fn new(gpu: &Gpu, grid: Grid, has_dust: bool, beat: &mut dyn FnMut()) -> Result<Self> {
        let needed = needed_memory(&grid, has_dust);
        if let Some(free) = gpu.free_memory()
            && free < needed
        {
            bail!(
                "a grid of {:?} cells needs {} MB, but only {} MB are free",
                grid.cells,
                needed >> 20,
                free >> 20
            );
        }
        let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let mut solver = Self::allocate(gpu, grid, has_dust);
        if let Some(error) = pollster::block_on(scope.pop()) {
            return Err(error).wrap_err("the graphics card has not enough memory");
        }
        solver.reset(gpu, beat)?;
        Ok(solver)
    }

    fn allocate(gpu: &Gpu, grid: Grid, has_dust: bool) -> Self {
        let device = &gpu.device;
        let workshop = Workshop::new(gpu);
        let uniform = buffer(
            gpu,
            "frame uniform",
            size_of::<FrameUniform>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smooth sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let uniform_binding = |has_dynamic_offset, size| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset,
            min_binding_size: std::num::NonZeroU64::new(size),
        };
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame layout"),
            entries: &[
                layout_entry(0, uniform_binding(false, size_of::<FrameUniform>() as u64)),
                layout_entry(1, uniform_binding(true, size_of::<PieceUniform>() as u64)),
                layout_entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &frame_layout,
            entries: &[
                bind(0, uniform.as_entire_binding()),
                bind(
                    1,
                    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &workshop.pieces,
                        offset: 0,
                        size: std::num::NonZeroU64::new(size_of::<PieceUniform>() as u64),
                    }),
                ),
                bind(2, wgpu::BindingResource::Sampler(&sampler)),
            ],
        });
        let kernels = Kernels::new(device, &frame_layout);
        let volume = |label, sides| create_volume(gpu, label, sides);
        let velocity = ["velocity a", "velocity b", "velocity c"].map(|label| volume(label, grid.faces()));
        let matter = ["matter a", "matter b", "matter c"].map(|label| volume(label, grid.cells));
        let sides = if has_dust { grid.cells } else { [1; 3] };
        let dust = ["dust a", "dust b", "dust c"].map(|label| volume(label, sides));
        let speed_usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        Self {
            grid,
            has_dust,
            frames: 0,
            fastest: 0.0,
            is_stale: false,
            method: PressureMethod::Multigrid(CYCLES),
            uniform,
            frame_group,
            levels: create_levels(gpu, &kernels, grid.cells),
            kernels,
            velocity,
            matter,
            dust,
            curl: volume("curl", grid.cells),
            // Pictures go through this one, too, and their rows are longer.
            expansion: cells(
                gpu,
                "expansion",
                [grid.cells[0].next_multiple_of(64), grid.cells[1], grid.cells[2]],
            ),
            dust_picture: cells(gpu, "dust picture", [sides[0].next_multiple_of(64), sides[1], sides[2]]),
            speed: buffer(gpu, "speed", 16, speed_usage),
            speed_readback: buffer(
                gpu,
                "speed readback",
                16,
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            workshop,
        }
    }

    /// Goes back to still, clean air.
    pub(crate) fn reset(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
        self.frames = 0;
        self.fastest = 0.0;
        self.is_stale = false;
        self.workshop.finish(gpu, beat)?;
        let uniform = FrameUniform {
            size: self.grid.cells,
            has_dust: u32::from(self.has_dust),
            ambient: AMBIENT,
            ..bytemuck::Zeroable::zeroed()
        };
        gpu.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        for (kernel, volume, side) in [
            (&self.kernels.start_velocity, &self.velocity[0], self.grid.faces()),
            (&self.kernels.start_matter, &self.matter[0], self.grid.cells),
            // It writes zeros, whatever its name is.
            (&self.kernels.start_velocity, &self.dust[0], self.dust_sides()),
        ] {
            let group = group(
                gpu,
                kernel,
                &[bind(3, wgpu::BindingResource::TextureView(&volume.view))],
            );
            let groups = [&self.frame_group, &group];
            self.workshop
                .run(gpu, kernel, groups, side, PieceUniform::default(), beat)?;
        }
        if let Some(level) = self.levels.first() {
            self.workshop.encoder(gpu).clear_buffer(&level.pressure, 0, None);
        }
        self.workshop.finish(gpu, beat)
    }

    fn dust_sides(&self) -> [u32; 3] {
        if self.has_dust { self.grid.cells } else { [1; 3] }
    }

    /// Its cells.
    pub(crate) fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Whether there is room for dust.
    pub(crate) fn has_dust(&self) -> bool {
        self.has_dust
    }

    /// Frames done since the start.
    pub(crate) fn frames(&self) -> u32 {
        self.frames
    }

    /// Remembers that the frames so far belong to other settings.
    pub(crate) fn invalidate(&mut self) {
        self.is_stale = true;
    }

    /// Whether the simulation has to start again.
    pub(crate) fn is_stale(&self) -> bool {
        self.is_stale
    }

    /// How much soot and dust there is, and how much of it touches the walls.
    #[cfg(test)]
    pub(crate) fn smoke(&self, gpu: &Gpu) -> (f32, f32) {
        let [width, height, depth] = self.grid.cells;
        let mut amounts: Vec<f32> = tests::volume(gpu, &self.matter[0].texture)
            .iter()
            .map(|cell| cell[0] + cell[1..].iter().sum::<f32>() * 1.0e-30)
            .collect();
        if self.has_dust {
            let dust = tests::volume(gpu, &self.dust[0].texture);
            for (amount, cell) in amounts.iter_mut().zip(dust) {
                *amount += cell[3];
            }
        }
        let is_at_wall = |index: usize| {
            let index = u32::try_from(index).expect("small");
            let (x, z) = (index % width, index / width / height);
            x < 2 || z < 2 || x >= width - 2 || z >= depth - 2
        };
        let walls = amounts.iter().enumerate().filter(|(index, _)| is_at_wall(*index));
        (amounts.iter().sum(), walls.map(|(_, amount)| amount).sum())
    }

    /// Soot, temperature, fuel and oxygen as they are now.
    #[cfg(test)]
    pub(crate) fn matter(&self) -> &wgpu::Texture {
        &self.matter[0].texture
    }

    /// The frame as it is now, to be drawn.
    pub(crate) fn picture(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<Picture> {
        // The expansion is written anew in every step.
        let group = group(
            gpu,
            &self.kernels.pack,
            &[
                bind(0, wgpu::BindingResource::TextureView(&self.matter[0].view)),
                bind(4, self.expansion.as_entire_binding()),
                bind(5, self.dust_picture.as_entire_binding()),
                bind(9, wgpu::BindingResource::TextureView(&self.dust[0].view)),
            ],
        );
        let groups = [&self.frame_group, &group];
        self.workshop.run(
            gpu,
            &self.kernels.pack,
            groups,
            self.grid.cells,
            PieceUniform::default(),
            beat,
        )?;
        self.collect_picture(gpu, beat)
    }

    /// Goes from picture `a` to picture `b`, where `share` is the part of the second one.
    pub(crate) fn mix(
        &mut self,
        gpu: &Gpu,
        [a, b]: [&Picture; 2],
        share: f32,
        beat: &mut dyn FnMut(),
    ) -> Result<Picture> {
        let view = |texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor::default());
        let dust = |picture: &Picture| picture.dust.as_ref().map_or_else(|| self.dust[0].view.clone(), view);
        let views = [view(&a.matter), view(&b.matter), dust(a), dust(b)];
        let texture = |slot, view| bind(slot, wgpu::BindingResource::TextureView(view));
        let group = group(
            gpu,
            &self.kernels.mix_pictures,
            &[
                texture(0, &views[0]),
                texture(1, &views[1]),
                texture(2, &views[2]),
                bind(4, self.expansion.as_entire_binding()),
                bind(5, self.dust_picture.as_entire_binding()),
                texture(9, &views[3]),
            ],
        );
        let piece = PieceUniform {
            share,
            ..PieceUniform::default()
        };
        let groups = [&self.frame_group, &group];
        self.workshop
            .run(gpu, &self.kernels.mix_pictures, groups, self.grid.cells, piece, beat)?;
        self.collect_picture(gpu, beat)
    }

    /// The frame as it is now as numbers, for soot and temperature and for the dust, packed as in the shader `pack`.
    pub(crate) fn read_picture(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<(Vec<u32>, Option<Vec<u32>>)> {
        self.picture(gpu, beat)?;
        let [width, height, depth] = self.grid.cells;
        let bytes = u64::from(width.next_multiple_of(64) * height * depth) * 4;
        let sources = [Some(&self.expansion), self.has_dust.then_some(&self.dust_picture)];
        let targets = sources.map(|source| {
            source.map(|source| {
                let usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;
                let target = buffer(gpu, "exported picture", bytes, usage);
                self.workshop
                    .encoder(gpu)
                    .copy_buffer_to_buffer(source, 0, &target, 0, bytes);
                target
            })
        });
        self.workshop.finish(gpu, beat)?;
        let read = |target: &wgpu::Buffer| -> Result<Vec<u32>> {
            let mut numbers = vec![0_u32; usize::try_from(bytes / 4)?];
            read_buffer(gpu, target, bytemuck::cast_slice_mut(&mut numbers))?;
            Ok(numbers)
        };
        let [matter, dust] = &targets;
        let matter = matter.as_ref().ok_or_else(|| eyre!("there is always soot"))?;
        Ok((read(matter)?, dust.as_ref().map(read).transpose()?))
    }

    /// Copies a picture out of the buffers the shaders write it to.
    fn collect_picture(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<Picture> {
        let [width, height, _] = self.grid.cells;
        let size = extent(self.grid.cells);
        let mut copy = |label, format, buffer: &wgpu::Buffer| {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            self.workshop.encoder(gpu).copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width.next_multiple_of(64) * 4),
                        rows_per_image: Some(height),
                    },
                },
                texture.as_image_copy(),
                size,
            );
            texture
        };
        let picture = Picture {
            matter: copy("picture of the matter", wgpu::TextureFormat::Rg16Float, &self.expansion),
            dust: self.has_dust.then(|| {
                copy(
                    "picture of the dust",
                    wgpu::TextureFormat::Rgba8Unorm,
                    &self.dust_picture,
                )
            }),
        };
        self.workshop.finish(gpu, beat)?;
        Ok(picture)
    }

    /// Copies everything that is needed to go on from here.
    pub(crate) fn save(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<Checkpoint> {
        let pressure = &self.levels[0].pressure;
        let usage = wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        let checkpoint = Checkpoint {
            frame: self.frames,
            fastest: self.fastest,
            velocity: create_volume(gpu, "saved velocity", self.grid.faces()).texture,
            matter: create_volume(gpu, "saved matter", self.grid.cells).texture,
            dust: self
                .has_dust
                .then(|| create_volume(gpu, "saved dust", self.grid.cells).texture),
            pressure: buffer(gpu, "saved pressure", pressure.size(), usage),
        };
        let encoder = self.workshop.encoder(gpu);
        let dust = checkpoint.dust.as_ref().map(|dust| (&self.dust[0].texture, dust));
        for (from, to) in [
            (&self.velocity[0].texture, &checkpoint.velocity),
            (&self.matter[0].texture, &checkpoint.matter),
        ]
        .into_iter()
        .chain(dust)
        {
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
        }
        encoder.copy_buffer_to_buffer(pressure, 0, &checkpoint.pressure, 0, pressure.size());
        self.workshop.finish(gpu, beat)?;
        Ok(checkpoint)
    }

    /// Goes back to a frame [saved](Self::save) from this simulation.
    pub(crate) fn restore(&mut self, gpu: &Gpu, checkpoint: &Checkpoint, beat: &mut dyn FnMut()) -> Result<()> {
        let encoder = self.workshop.encoder(gpu);
        let dust = checkpoint.dust.as_ref().map(|dust| (dust, &self.dust[0].texture));
        for (from, to) in [
            (&checkpoint.velocity, &self.velocity[0].texture),
            (&checkpoint.matter, &self.matter[0].texture),
        ]
        .into_iter()
        .chain(dust)
        {
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
        }
        let pressure = &checkpoint.pressure;
        encoder.copy_buffer_to_buffer(pressure, 0, &self.levels[0].pressure, 0, pressure.size());
        self.workshop.finish(gpu, beat)?;
        self.frames = checkpoint.frame;
        self.fastest = checkpoint.fastest;
        self.is_stale = false;
        Ok(())
    }

    /// Simulates one frame, in as many steps as its speed needs; returns how many.
    ///
    /// The number depends only on the simulation itself, so the same settings always give the same result. `moment`
    /// tells the numbers at a time in frames, and what particles leave behind from there on for a number of
    /// seconds.
    pub(crate) fn advance(
        &mut self,
        gpu: &Gpu,
        moment: &dyn Fn(f32, f32) -> (Settings, Vec<Trail>),
        rate: u32,
        beat: &mut dyn FnMut(),
    ) -> Result<u32> {
        let duration = 1.0 / rate as f32;
        let (settings, _) = moment(self.frames as f32, 0.0);
        let emitted = settings
            .emitters
            .iter()
            .filter(|emitter| emitter.strength > 0.0)
            .map(|emitter| emitter.lift.abs().max(emitter.spread).max(emitter.push) * (1.0 + 0.5 * emitter.uneven))
            .fold(0.0, f32::max);
        let speed = self.fastest.max(emitted) + settings.simulation.wind.abs();
        let distance = speed * duration / self.grid.cell;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "cut to a small positive range"
        )]
        let needed = (distance / CELLS_PER_STEP).ceil().clamp(1.0, MOST_SUBSTEPS as f32) as u32;
        let steps = needed.max(settings.simulation.substeps).min(MOST_SUBSTEPS);
        let step = duration / steps as f32;
        for index in 0..steps {
            let time = self.frames as f32 * duration + index as f32 * step;
            // The numbers must not change under steps that were not given to the GPU yet.
            self.workshop.finish(gpu, beat)?;
            let (settings, trails) = moment(self.frames as f32 + index as f32 / steps as f32, step);
            let uniform = FrameUniform::new(&settings, &trails, &self.grid, self.has_dust, step, time);
            gpu.queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
            self.step(gpu, beat)?;
        }
        self.measure(gpu, beat)?;
        self.frames += 1;
        Ok(steps)
    }

    /// Pieces of work and their times since the last call.
    pub(crate) fn take_stats(&mut self) -> Stats {
        self.workshop.take_stats()
    }

    fn step(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
        let (size, faces) = (self.grid.cells, self.grid.faces());
        let kernels = &self.kernels;
        let frame = &self.frame_group;
        let work = &mut self.workshop;
        let [velocity, next_velocity, moved_velocity] = &self.velocity;
        let [matter, next_matter, moved_matter] = &self.matter;
        let [dust, next_dust, moved_dust] = &self.dust;
        let finest = self.levels.first().ok_or_else(|| eyre!("the pressure has no levels"))?;
        let mut run = |kernel: &Kernel, side: [u32; 3], entries: &[wgpu::BindGroupEntry<'_>]| {
            let group = group(gpu, kernel, entries);
            work.run(gpu, kernel, [frame, &group], side, PieceUniform::default(), beat)
        };
        let view = |volume: &'_ Volume| volume.view.clone();
        let (v, v_next, v_moved) = (view(velocity), view(next_velocity), view(moved_velocity));
        let (m, m_next, m_moved) = (view(matter), view(next_matter), view(moved_matter));
        let (d, d_next, d_moved) = (view(dust), view(next_dust), view(moved_dust));
        let curl = view(&self.curl);
        let texture = |slot, view| bind(slot, wgpu::BindingResource::TextureView(view));

        run(&kernels.move_velocity, faces, &[texture(0, &v), texture(3, &v_moved)])?;
        run(
            &kernels.correct_velocity,
            faces,
            &[texture(0, &v), texture(1, &v_moved), texture(3, &v_next)],
        )?;
        run(
            &kernels.move_matter,
            size,
            &[texture(0, &v), texture(1, &m), texture(3, &m_moved)],
        )?;
        run(
            &kernels.correct_matter,
            size,
            &[
                texture(0, &v),
                texture(1, &m),
                texture(2, &m_moved),
                texture(3, &m_next),
            ],
        )?;
        if self.has_dust {
            run(
                &kernels.move_dust,
                size,
                &[texture(0, &v), texture(1, &d), texture(3, &d_moved)],
            )?;
            run(
                &kernels.correct_dust,
                size,
                &[
                    texture(0, &v),
                    texture(1, &d),
                    texture(2, &d_moved),
                    texture(3, &d_next),
                ],
            )?;
        }
        run(
            &kernels.react,
            size,
            &[
                texture(0, &m_next),
                texture(3, &m),
                bind(4, self.expansion.as_entire_binding()),
                bind(5, finest.volume.as_entire_binding()),
            ],
        )?;
        run(&kernels.curl, size, &[texture(0, &v_next), texture(3, &curl)])?;
        run(
            &kernels.push,
            faces,
            &[
                texture(0, &v_next),
                texture(1, &m),
                texture(2, &curl),
                texture(3, &v),
                // Without dust there is only one cell, and the shader does not look at it.
                texture(9, if self.has_dust { &d_next } else { &d }),
            ],
        )?;
        run(
            &kernels.divergence,
            size,
            &[
                texture(0, &v),
                bind(4, self.expansion.as_entire_binding()),
                bind(5, finest.wanted.as_entire_binding()),
            ],
        )?;
        self.solve_pressure(gpu, beat)?;
        let finest = &self.levels[0];
        let project = &self.kernels.project;
        let group = group(
            gpu,
            project,
            &[
                texture(0, &v),
                texture(3, &v_next),
                bind(4, finest.pressure.as_entire_binding()),
                bind(6, finest.volume.as_entire_binding()),
            ],
        );
        self.workshop.run(
            gpu,
            project,
            [&self.frame_group, &group],
            faces,
            PieceUniform::default(),
            beat,
        )?;
        self.velocity.swap(0, 1);
        self.dust.swap(0, 1);
        Ok(())
    }

    fn solve_pressure(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
        for level in 0..self.levels.len() - 1 {
            let size = self.levels[level + 1].size;
            if let Some(group) = &self.levels[level].coarsen_volume {
                let piece = PieceUniform::of_level(size, 0);
                self.workshop.run(
                    gpu,
                    &self.kernels.coarsen,
                    [&self.frame_group, group],
                    size,
                    piece,
                    beat,
                )?;
            }
        }
        match self.method {
            PressureMethod::Multigrid(cycles) => {
                for _ in 0..cycles {
                    self.cycle(gpu, beat)?;
                }
                Ok(())
            }
            #[cfg(test)]
            PressureMethod::Jacobi(rounds) => self.jacobi(gpu, rounds, beat),
        }
    }

    /// From the finest level down to the coarsest one and back.
    fn cycle(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
        let last = self.levels.len() - 1;
        for index in 0..last {
            self.smooth(gpu, index, SMOOTHING, beat)?;
            let (level, coarser) = (&self.levels[index], &self.levels[index + 1]);
            let (Some(coarsen), size) = (&level.coarsen_rest, level.size) else {
                continue;
            };
            let frame = &self.frame_group;
            let piece = |size| PieceUniform::of_level(size, 0);
            let work = &mut self.workshop;
            work.run(
                gpu,
                &self.kernels.remainder,
                [frame, &level.remainder],
                size,
                piece(size),
                beat,
            )?;
            let half = coarser.size;
            work.run(gpu, &self.kernels.coarsen, [frame, coarsen], half, piece(half), beat)?;
            work.encoder(gpu).clear_buffer(&coarser.pressure, 0, None);
        }
        // Every round reaches one cell farther.
        let longest = self.levels[last].size.into_iter().max().unwrap_or(0);
        self.smooth(gpu, last, COARSEST_SMOOTHING.max(longest), beat)?;
        for index in (0..last).rev() {
            let level = &self.levels[index];
            if let Some(refine) = &level.refine {
                let size = level.size;
                let piece = PieceUniform::of_level(size, 0);
                self.workshop.run(
                    gpu,
                    &self.kernels.refine,
                    [&self.frame_group, refine],
                    size,
                    piece,
                    beat,
                )?;
            }
            self.smooth(gpu, index, SMOOTHING, beat)?;
        }
        Ok(())
    }

    fn smooth(&mut self, gpu: &Gpu, index: usize, rounds: u32, beat: &mut dyn FnMut()) -> Result<()> {
        let level = &self.levels[index];
        let size = level.size;
        for parity in (0..rounds).flat_map(|_| [0, 1]) {
            let piece = PieceUniform::of_level(size, parity);
            self.workshop.run(
                gpu,
                &self.kernels.smooth,
                [&self.frame_group, &level.smooth],
                size,
                piece,
                beat,
            )?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn jacobi(&mut self, gpu: &Gpu, rounds: u32, beat: &mut dyn FnMut()) -> Result<()> {
        let level = &self.levels[0];
        let bytes = level.pressure.size();
        let piece = PieceUniform::of_level(level.size, 0);
        for _ in 0..rounds {
            let groups = [&self.frame_group, &level.remainder];
            self.workshop
                .run(gpu, &self.kernels.jacobi, groups, level.size, piece, beat)?;
            self.workshop
                .encoder(gpu)
                .copy_buffer_to_buffer(&level.rest, 0, &level.pressure, 0, bytes);
        }
        Ok(())
    }

    /// Finds out how fast the gas is.
    fn measure(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
        self.workshop.encoder(gpu).clear_buffer(&self.speed, 0, None);
        let kernel = &self.kernels.find_fastest;
        let group = group(
            gpu,
            kernel,
            &[
                bind(0, wgpu::BindingResource::TextureView(&self.velocity[0].view)),
                bind(8, self.speed.as_entire_binding()),
            ],
        );
        let groups = [&self.frame_group, &group];
        self.workshop
            .run(gpu, kernel, groups, self.grid.cells, PieceUniform::default(), beat)?;
        self.workshop
            .encoder(gpu)
            .copy_buffer_to_buffer(&self.speed, 0, &self.speed_readback, 0, 16);
        self.workshop.finish(gpu, beat)?;
        let mut speed = [0_u32; 4];
        read_buffer(gpu, &self.speed_readback, bytemuck::cast_slice_mut(&mut speed))?;
        self.fastest = speed[0] as f32 / 100.0;
        Ok(())
    }
}

impl Kernels {
    fn new(device: &wgpu::Device, frame: &wgpu::BindGroupLayout) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("solver"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/solver.wgsl").into()),
        });
        let kernel = |name: &'static str, slots: &[u32], cost: f32| {
            let entries: Vec<_> = slots
                .iter()
                .map(|slot| {
                    let binding = match slot {
                        0..=2 | 9 => volume_binding(),
                        3 => wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: FORMAT,
                            view_dimension: wgpu::TextureViewDimension::D3,
                        },
                        _ => storage_binding(),
                    };
                    layout_entry(*slot, binding)
                })
                .collect();
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(name),
                entries: &entries,
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &[Some(frame), Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            });
            Kernel {
                name,
                pipeline,
                cost,
                stride: 1,
            }
        };
        Self {
            start_velocity: kernel("start_velocity", &[3], 1.0),
            start_matter: kernel("start_matter", &[3], 1.0),
            move_velocity: kernel("move_velocity", &[0, 3], 2.0),
            correct_velocity: kernel("correct_velocity", &[0, 1, 3], 2.0),
            move_matter: kernel("move_matter", &[0, 1, 3], 1.2),
            correct_matter: kernel("correct_matter", &[0, 1, 2, 3], 1.7),
            move_dust: kernel("move_dust", &[0, 1, 3], 1.2),
            correct_dust: kernel("correct_dust", &[0, 1, 2, 3], 3.0),
            react: kernel("react", &[0, 3, 4, 5], 4.0),
            curl: kernel("curl", &[0, 3], 1.4),
            push: kernel("push", &[0, 1, 2, 3, 9], 7.5),
            divergence: kernel("divergence", &[0, 4, 5], 0.7),
            smooth: Kernel {
                stride: 2,
                ..kernel("smooth_pressure", &[4, 5, 6], 1.0)
            },
            remainder: kernel("remainder", &[4, 5, 6, 7], 1.7),
            coarsen: kernel("coarsen", &[4, 5], 4.0),
            refine: kernel("refine", &[4, 5], 0.5),
            project: kernel("project", &[0, 3, 4, 6], 1.0),
            find_fastest: kernel("find_fastest", &[0, 8], 1.0),
            pack: kernel("pack", &[0, 4, 5, 9], 1.0),
            mix_pictures: kernel("mix_pictures", &[0, 1, 2, 4, 5, 9], 1.5),
            #[cfg(test)]
            jacobi: kernel("jacobi", &[4, 5, 6, 7], 1.0),
        }
    }
}

fn create_levels(gpu: &Gpu, kernels: &Kernels, size: [u32; 3]) -> Vec<Level> {
    let sizes: Vec<[u32; 3]> = std::iter::successors(Some(size), |size| {
        let is_large = size.iter().any(|side| *side > COARSEST);
        (is_large && size.iter().all(|side| side.is_multiple_of(2))).then(|| size.map(|side| side / 2))
    })
    .collect();
    let mut levels: Vec<Level> = Vec::new();
    // The coarser level has to exist first.
    for size in sizes.into_iter().rev() {
        let [pressure, wanted, volume, rest] =
            ["pressure", "wanted", "volume", "rest"].map(|label| cells(gpu, label, size));
        let coarser = levels.last();
        let pair = |kernel: &Kernel, from: &wgpu::Buffer, to: &wgpu::Buffer| {
            let entries = [bind(4, from.as_entire_binding()), bind(5, to.as_entire_binding())];
            group(gpu, kernel, &entries)
        };
        let all = [
            bind(4, pressure.as_entire_binding()),
            bind(5, wanted.as_entire_binding()),
            bind(6, volume.as_entire_binding()),
            bind(7, rest.as_entire_binding()),
        ];
        let level = Level {
            size,
            smooth: group(gpu, &kernels.smooth, &all[..3]),
            remainder: group(gpu, &kernels.remainder, &all),
            coarsen_rest: coarser.map(|coarser| pair(&kernels.coarsen, &rest, &coarser.wanted)),
            coarsen_volume: coarser.map(|coarser| pair(&kernels.coarsen, &volume, &coarser.volume)),
            refine: coarser.map(|coarser| pair(&kernels.refine, &pressure, &coarser.pressure)),
            pressure: pressure.clone(),
            wanted: wanted.clone(),
            volume: volume.clone(),
            #[cfg(test)]
            rest: rest.clone(),
        };
        levels.push(level);
    }
    levels.reverse();
    levels
}

fn group(gpu: &Gpu, kernel: &Kernel, entries: &[wgpu::BindGroupEntry<'_>]) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(kernel.name),
        layout: &kernel.pipeline.get_bind_group_layout(1),
        entries,
    })
}

fn buffer(gpu: &Gpu, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

/// One number for every cell.
fn cells(gpu: &Gpu, label: &str, size: [u32; 3]) -> wgpu::Buffer {
    let count: u64 = size.iter().map(|side| u64::from(*side)).product();
    let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
    buffer(gpu, label, count * 4, usage)
}

fn extent([width, height, depth]: [u32; 3]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: depth,
    }
}

fn create_volume(gpu: &Gpu, label: &str, sides: [u32; 3]) -> Volume {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent(sides),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Volume { texture, view }
}

/// Copies the start of a buffer whose GPU work is finished.
pub(crate) fn read_buffer(gpu: &Gpu, buffer: &wgpu::Buffer, output: &mut [u8]) -> Result<()> {
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        // The receiver only goes away when waiting has already failed.
        let _ = sender.send(result);
    });
    gpu.device
        .poll(wgpu::PollType::Poll)
        .wrap_err("the GPU could not be asked")?;
    receiver
        .recv_timeout(Duration::from_secs(1))
        .wrap_err("the data did not arrive")?
        .wrap_err("the data could not be mapped")?;
    let mapped = buffer.get_mapped_range(..).wrap_err("the data is not mapped")?;
    output
        .get_mut(..mapped.len())
        .ok_or_else(|| eyre!("there is not enough room for the data"))?
        .copy_from_slice(&mapped);
    drop(mapped);
    buffer.unmap();
    Ok(())
}

#[cfg(test)]
mod tests {
    use effectcore_core::{NodeKind, Param, Plan, Preset, Project, Value};

    use super::*;
    use crate::gpu::AdapterChoice;

    /// A cube of 4 meters.
    fn cube(cells: u32) -> Grid {
        Grid::new(cells, 4.0, 4.0)
    }

    fn still(settings: &Settings) -> impl Fn(f32, f32) -> (Settings, Vec<Trail>) {
        |_, _| (settings.clone(), Vec::new())
    }

    fn gpu() -> Gpu {
        Gpu::open(AdapterChoice::Fast).expect("the tests need a graphics card")
    }

    fn plan(preset: Preset, changes: &[(NodeKind, Param, f32)]) -> Plan {
        let mut project = Project::from(preset);
        for (kind, param, value) in changes {
            let id = project.graph.first(*kind).expect("the preset has it").id;
            let node = project.graph.node_mut(id).expect("found above");
            *node.value_mut(*param).expect("the node has it") = Value::from(*value);
        }
        project.plan().expect("a preset gives a picture")
    }

    fn run(gpu: &Gpu, solver: &mut Solver, plan: &Plan, frames: u32) {
        for _ in 0..frames {
            let moment = |time, _| (plan.at(time), Vec::new());
            solver.advance(gpu, &moment, 30, &mut || ()).expect("advanced");
        }
    }

    fn numbers(gpu: &Gpu, source: &wgpu::Buffer) -> Vec<f32> {
        let usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;
        let target = buffer(gpu, "readback", source.size(), usage);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(source, 0, &target, 0, source.size());
        gpu.run(encoder, &mut || ()).expect("copied");
        let mut output = vec![0.0_f32; usize::try_from(source.size() / 4).expect("small")];
        read_buffer(gpu, &target, bytemuck::cast_slice_mut(&mut output)).expect("read");
        output
    }

    /// The cells of a volume, x first.
    pub(super) fn volume(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
        let (side, height) = (texture.width(), texture.height());
        let row = (side * 8).next_multiple_of(256);
        let usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;
        let target = buffer(
            gpu,
            "readback",
            u64::from(row * height) * u64::from(texture.depth_or_array_layers()),
            usage,
        );
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &target,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            texture.size(),
        );
        gpu.run(encoder, &mut || ()).expect("copied");
        let mut bytes = vec![0_u8; usize::try_from(target.size()).expect("small")];
        read_buffer(gpu, &target, &mut bytes).expect("read");
        bytes
            .chunks_exact(row as usize)
            .flat_map(|row| bytemuck::pod_collect_to_vec::<u8, [u16; 4]>(&row[..side as usize * 8]))
            .map(|cell| cell.map(|bits| half::f16::from_bits(bits).to_f32()))
            .collect()
    }

    fn sum(cells: &[[f32; 4]], channel: usize) -> f32 {
        cells.iter().map(|cell| cell[channel]).sum()
    }

    /// Largest and typical divergence that should not be there, as speed per cell and in meters per second.
    fn leak(gpu: &Gpu, solver: &Solver) -> (f32, f32) {
        let [width, height, depth] = solver.grid.cells.map(|side| side as usize);
        let velocity = volume(gpu, &solver.velocity[0].texture);
        let expansion = numbers(gpu, &solver.expansion);
        let cell = solver.grid.cell;
        let at = |x: usize, y: usize, z: usize| velocity[x + (width + 1) * (y + (height + 1) * z)];
        let (mut largest, mut squares) = (0.0_f32, 0.0_f32);
        for z in 0..depth {
            for y in 0..height {
                for x in 0..width {
                    let here = at(x, y, z);
                    let spread =
                        at(x + 1, y, z)[0] - here[0] + at(x, y + 1, z)[1] - here[1] + at(x, y, z + 1)[2] - here[2];
                    let error = spread - expansion[x + width * (y + height * z)] * cell;
                    largest = largest.max(error.abs());
                    squares += error * error;
                }
            }
        }
        (largest, (squares / (width * height * depth) as f32).sqrt())
    }

    #[test]
    fn gas_does_not_appear_or_vanish() {
        let gpu = gpu();
        for preset in Preset::ALL {
            let plan = plan(preset, &[]);
            let box_size = plan.at(0.0).simulation;
            let grid = Grid::new(64, box_size.width, box_size.height);
            let mut solver = Solver::new(&gpu, grid, false, &mut || ()).expect("created");
            run(&gpu, &mut solver, &plan, 10);
            let (largest, typical) = leak(&gpu, &solver);
            assert!(solver.fastest > 0.5, "{preset:?} does not move");
            assert!(
                typical < solver.fastest * 0.002 && largest < solver.fastest * 0.05,
                "{preset:?}: typical {typical}, largest {largest}, speed {}",
                solver.fastest
            );
        }
    }

    #[test]
    fn boxes_of_any_shape_have_about_as_many_cells() {
        assert_eq!(Grid::new(128, 4.0, 4.0).cells, [128; 3]);
        assert_eq!(Grid::new(64, 2.0, 4.0).cells, [48, 96, 48]);
        for (width, height) in [(0.3, 80.0), (80.0, 0.3), (12.0, 30.0)] {
            let grid = Grid::new(128, width, height);
            assert!(grid.cells.iter().all(|side| (16..=512).contains(side)), "{grid:?}");
            assert!((grid.size()[0] - width).abs() < 0.01);
        }
    }

    #[test]
    fn gas_does_not_vanish_in_a_tall_or_a_flat_box() {
        let gpu = gpu();
        for (width, height) in [(3.0, 8.0), (6.0, 2.0)] {
            let grid = Grid::new(64, width, height);
            let mut solver = Solver::new(&gpu, grid, false, &mut || ()).expect("created");
            run(&gpu, &mut solver, &plan(Preset::SmallExplosion, &[]), 10);
            let (largest, typical) = leak(&gpu, &solver);
            assert!(
                typical < solver.fastest * 0.004 && largest < solver.fastest * 0.08,
                "{:?}: typical {typical}, largest {largest}, speed {}",
                grid.cells,
                solver.fastest
            );
        }
    }

    #[test]
    fn dust_keeps_its_color_sinks_and_survives_a_checkpoint() {
        let gpu = gpu();
        let changes = [
            (NodeKind::Emitter, Param::Smoke, 0.0),
            (NodeKind::Emitter, Param::Heat, 293.0),
            (NodeKind::Emitter, Param::Lift, 0.0),
            (NodeKind::Emitter, Param::Dust, 20.0),
            (NodeKind::Emitter, Param::Red, 0.6),
            (NodeKind::Emitter, Param::Green, 0.3),
            (NodeKind::Emitter, Param::Blue, 0.1),
            (NodeKind::Turbulence, Param::Strength, 0.0),
            (NodeKind::Shape, Param::PositionY, 2.0),
            (NodeKind::Simulation, Param::DustFall, 1.0),
        ];
        let plan = plan(Preset::Smoke, &changes);
        assert!(plan.has_dust());
        let mut solver = Solver::new(&gpu, cube(64), true, &mut || ()).expect("created");
        run(&gpu, &mut solver, &plan, 20);
        let cells = volume(&gpu, &solver.dust[0].texture);
        let amount = sum(&cells, 3);
        assert!(amount > 1.0);
        for (channel, wanted) in [(0, 0.6), (1, 0.3), (2, 0.1)] {
            let color = sum(&cells, channel) / amount;
            assert!((color - wanted).abs() < 0.02, "{color} instead of {wanted}");
        }
        let middle: f32 = cells
            .iter()
            .enumerate()
            .map(|(i, cell)| cell[3] * (i / 64 % 64) as f32)
            .sum();
        assert!(middle / amount < 30.0, "dust does not sink: {}", middle / amount);
        let checkpoint = solver.save(&gpu, &mut || ()).expect("saved");
        run(&gpu, &mut solver, &plan, 3);
        let later = volume(&gpu, &solver.dust[0].texture);
        solver.restore(&gpu, &checkpoint, &mut || ()).expect("restored");
        run(&gpu, &mut solver, &plan, 3);
        let is_same = later == volume(&gpu, &solver.dust[0].texture);
        assert!(is_same, "the dust comes out the same again");
    }

    #[test]
    fn the_fast_pressure_agrees_with_the_plain_one() {
        let gpu = gpu();
        let pressure = |method| {
            let mut solver = Solver::new(&gpu, cube(32), false, &mut || ()).expect("created");
            solver.method = method;
            run(&gpu, &mut solver, &plan(Preset::Smoke, &[]), 1);
            numbers(&gpu, &solver.levels[0].pressure)
        };
        let plain = pressure(PressureMethod::Jacobi(4000));
        // More rounds than usual, because there is no last pressure to start from.
        let fast = pressure(PressureMethod::Multigrid(4));
        let largest = plain.iter().fold(0.0_f32, |largest, value| largest.max(value.abs()));
        let error = plain
            .iter()
            .zip(&fast)
            .fold(0.0_f32, |most, (a, b)| most.max((a - b).abs()));
        assert!(largest > 0.0 && error < largest * 0.01, "error {error} of {largest}");
    }

    #[test]
    fn smoke_rises_and_stays_finite() {
        let gpu = gpu();
        let mut solver = Solver::new(&gpu, cube(64), false, &mut || ()).expect("created");
        let plan = plan(Preset::Smoke, &[]);
        let height = |cells: &[[f32; 4]]| {
            let weighted: f32 = cells
                .iter()
                .enumerate()
                .map(|(i, cell)| cell[0] * (i / 64 % 64) as f32)
                .sum();
            weighted / sum(cells, 0)
        };
        run(&gpu, &mut solver, &plan, 10);
        let early = height(&volume(&gpu, solver.matter()));
        run(&gpu, &mut solver, &plan, 140);
        let cells = volume(&gpu, solver.matter());
        assert!(cells.iter().flatten().all(|value| value.is_finite()));
        assert!(cells.iter().all(|cell| cell[0] >= 0.0));
        assert!(height(&cells) > early + 8.0, "{early} to {}", height(&cells));
    }

    #[test]
    fn the_same_settings_give_the_same_smoke() {
        let gpu = gpu();
        let plan = plan(Preset::SmallExplosion, &[]);
        let mut solver = Solver::new(&gpu, cube(64), false, &mut || ()).expect("created");
        run(&gpu, &mut solver, &plan, 12);
        let first = volume(&gpu, solver.matter());
        solver.reset(&gpu, &mut || ()).expect("reset");
        run(&gpu, &mut solver, &plan, 12);
        assert!(
            first == volume(&gpu, solver.matter()),
            "starting again changes the result"
        );
        solver.reset(&gpu, &mut || ()).expect("reset");
        run(&gpu, &mut solver, &plan, 5);
        let checkpoint = solver.save(&gpu, &mut || ()).expect("saved");
        run(&gpu, &mut solver, &plan, 9);
        solver.restore(&gpu, &checkpoint, &mut || ()).expect("restored");
        assert_eq!(solver.frames(), 5);
        run(&gpu, &mut solver, &plan, 7);
        assert!(
            first == volume(&gpu, solver.matter()),
            "going on from a checkpoint changes the result"
        );
    }

    /// Gives every cell its matter.
    fn fill(gpu: &Gpu, volume: &Volume, cell: impl Fn([f32; 3]) -> [f32; 4]) {
        let side = volume.texture.width();
        let middle = |i: u32| (i as f32 + 0.5) / side as f32;
        let cells: Vec<[u16; 4]> = (0..side.pow(3))
            .map(|i| [middle(i % side), middle(i / side % side), middle(i / side / side)])
            .map(|place| cell(place).map(|value| half::f16::from_f32(value).to_bits()))
            .collect();
        gpu.queue.write_texture(
            volume.texture.as_image_copy(),
            bytemuck::cast_slice(&cells),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side * 8),
                rows_per_image: Some(side),
            },
            volume.texture.size(),
        );
    }

    /// Settings of a fire in still air, which nothing but its own heat moves.
    fn quiet_fire(changes: &[(NodeKind, Param, f32)]) -> Settings {
        let quiet = [
            (NodeKind::Emitter, Param::Strength, 0.0),
            (NodeKind::Turbulence, Param::Strength, 0.0),
            (NodeKind::Simulation, Param::Vorticity, 0.0),
            (NodeKind::Simulation, Param::Buoyancy, 0.0),
            (NodeKind::Simulation, Param::Dissipation, 0.0),
            (NodeKind::Simulation, Param::Cooling, 0.0),
            (NodeKind::Combustion, Param::Expansion, 1.0),
        ];
        plan(Preset::SmallExplosion, &[&quiet, changes].concat()).at(0.0)
    }

    /// The matter in the middle of a box that was filled evenly.
    fn after(gpu: &Gpu, settings: &Settings, start: [f32; 4], frames: u32) -> [f32; 4] {
        let mut solver = Solver::new(gpu, cube(32), false, &mut || ()).expect("created");
        fill(gpu, &solver.matter[0], |_| start);
        for _ in 0..frames {
            solver.advance(gpu, &still(settings), 30, &mut || ()).expect("advanced");
        }
        volume(gpu, solver.matter())[16 + 32 * (8 + 32 * 16)]
    }

    #[test]
    fn burned_fuel_matches_the_oxygen_and_the_heat() {
        let gpu = gpu();
        let settings = quiet_fire(&[
            (NodeKind::Combustion, Param::OxygenNeed, 2.0),
            (NodeKind::Combustion, Param::BurnHeat, 1000.0),
            // The volume of the whole box would grow, which the air at its sides would disturb.
            (NodeKind::Combustion, Param::Expansion, 0.0),
        ]);
        let [_, temperature, fuel, oxygen] = after(&gpu, &settings, [0.0, 1200.0, 0.25, 1.0], 5);
        // Few frames, because every step cuts the numbers to 16 bits, which adds up.
        let burned = 0.25 - fuel;
        assert!(burned > 0.1, "only {burned} has burned");
        assert!((1.0 - oxygen - 2.0 * burned).abs() < 0.01, "oxygen {oxygen}");
        assert!((temperature - 1200.0 - 1000.0 * burned).abs() < 10.0, "{temperature} K");
    }

    #[test]
    fn a_fire_without_oxygen_goes_out_and_leaves_soot() {
        let gpu = gpu();
        let settings = quiet_fire(&[
            (NodeKind::Combustion, Param::Expansion, 0.0),
            (NodeKind::Simulation, Param::Cooling, 2.0),
        ]);
        let [soot, temperature, ..] = after(&gpu, &settings, [1.0, 1500.0, 2.0, 0.0], 90);
        assert!(temperature < 600.0, "still {temperature} K");
        assert!(soot > 1.5 && soot < 1.0 + 2.0 * 1.2, "soot {soot}");
    }

    #[test]
    fn a_ball_of_gas_grows_as_it_gets_hotter() {
        let gpu = gpu();
        let settings = quiet_fire(&[
            (NodeKind::Combustion, Param::Ignition, 500.0),
            (NodeKind::Combustion, Param::OxygenNeed, 0.0),
            (NodeKind::Combustion, Param::BurnHeat, 500.0),
            (NodeKind::Combustion, Param::SootYield, 0.0),
        ]);
        let mut solver = Solver::new(&gpu, cube(64), false, &mut || ()).expect("created");
        // The soot marks the ball.
        fill(&gpu, &solver.matter[0], |[x, y, z]| {
            let distance = ((x - 0.5).powi(2) + (y - 0.5).powi(2) + (z - 0.5).powi(2)).sqrt();
            if distance < 0.3 {
                [1.0, 700.0, 1.0, 1.0]
            } else {
                [0.0, AMBIENT, 0.0, 1.0]
            }
        });
        let measure = |solver: &Solver| {
            let mut ball = volume(&gpu, solver.matter());
            ball.retain(|cell| cell[0] > 0.5);
            (ball.len() as f32, sum(&ball, 1) / ball.len() as f32)
        };
        let (size, temperature) = measure(&solver);
        for _ in 0..20 {
            solver
                .advance(&gpu, &still(&settings), 30, &mut || ())
                .expect("advanced");
        }
        let (new_size, new_temperature) = measure(&solver);
        let (growth, wanted) = (new_size / size, new_temperature / temperature);
        assert!(wanted > 1.5, "only {wanted} times as hot");
        assert!(
            (growth / wanted - 1.0).abs() < 0.1,
            "{growth} times as large, but {wanted} times as hot"
        );
    }

    /// `cargo test --release times_every_pass -- --ignored --nocapture`
    #[test]
    #[ignore = "measures for people"]
    fn times_every_pass() {
        let gpu = gpu();
        let mut solver = Solver::new(&gpu, cube(128), false, &mut || ()).expect("created");
        let plan = plan(Preset::Smoke, &[]);
        run(&gpu, &mut solver, &plan, 60);
        for preset in Preset::ALL {
            for cycles in 1..=4 {
                let mut solver = Solver::new(&gpu, cube(64), false, &mut || ()).expect("created");
                solver.method = PressureMethod::Multigrid(cycles);
                run(&gpu, &mut solver, &self::plan(preset, &[]), 10);
                let (largest, typical) = leak(&gpu, &solver);
                let speed = solver.fastest / 100.0;
                println!(
                    "{preset:?}, {cycles} rounds: divergence {:.4} % of the speed, at most {:.2} %",
                    typical / speed,
                    largest / speed
                );
            }
        }
        for is_profiled in [false, true] {
            solver.workshop.profile = is_profiled.then(|| crate::work::Profile::new(&gpu));
            solver.take_stats();
            let mut steps = 0;
            let started = std::time::Instant::now();
            for _ in 0..30 {
                let moment = |time, _| (plan.at(time), Vec::new());
                steps += solver.advance(&gpu, &moment, 30, &mut || ()).expect("advanced");
            }
            let wall = started.elapsed().as_secs_f64() * 1000.0;
            let steps = f64::from(steps);
            let stats = solver.take_stats();
            println!(
                "per step: {:.2} ms in all, {:.2} ms waiting for the GPU, {:.1} submissions",
                wall / steps,
                stats.sum.as_secs_f64() * 1000.0 / steps,
                f64::from(stats.submissions) / steps
            );
            if let Some(profile) = solver.workshop.profile.take() {
                let mut times: Vec<_> = profile.times.into_iter().collect();
                times.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
                let sum: f64 = times.iter().map(|(_, (_, time))| time).sum();
                println!("per step, measured by the GPU: {:.2} ms", sum / steps);
                for ((name, side), (count, time)) in times {
                    println!(
                        "{name:18} {side:?} {:5.1}x {:.3} ms",
                        f64::from(count) / steps,
                        time / steps
                    );
                }
            }
        }
    }
}
