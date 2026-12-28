//! Many small steps on the GPU, put together into pieces that are neither too long nor too short.

use std::time::Duration;

use color_eyre::eyre::Result;

use crate::gpu::{Gpu, TARGET_MS};

/// Bytes from the numbers of one step to those of the next.
const STRIDE: u32 = 256;
/// Most steps in a piece.
const MOST_STEPS: u32 = 256;
/// What every step costs, however small it is.
const STEP_COST: f32 = 5.0e5;
/// Cells a workgroup covers along each side.
const GROUP: u32 = 4;

/// The same as `Piece` in `solver.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct PieceUniform {
    pub(crate) first: u32,
    pub(crate) parity: u32,
    pub(crate) share: f32,
    pub(crate) padding: u32,
    pub(crate) size: [u32; 4],
}

impl PieceUniform {
    /// For a level of the pressure solver.
    pub(crate) fn of_level([x, y, z]: [u32; 3], parity: u32) -> Self {
        Self {
            parity,
            size: [x, y, z, 0],
            ..Self::default()
        }
    }
}

/// Counts and times pieces of work.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Stats {
    pub(crate) submissions: u32,
    pub(crate) longest: Duration,
    pub(crate) sum: Duration,
}

impl Stats {
    pub(crate) fn record(&mut self, time: Duration) {
        self.submissions += 1;
        self.longest = self.longest.max(time);
        self.sum += time;
    }
}

/// A shader and how much one of its cells costs, compared with a step of the pressure solver.
#[derive(Debug)]
pub(crate) struct Kernel {
    pub(crate) name: &'static str,
    pub(crate) pipeline: wgpu::ComputePipeline,
    pub(crate) cost: f32,
    /// Cells along x for each one it works on.
    pub(crate) stride: u32,
}

/// Times of the single steps, taken by the graphics card itself.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct Profile {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    steps: Vec<(&'static str, [u32; 3])>,
    /// Name, size of the grid, number and time in milliseconds.
    pub(crate) times: std::collections::BTreeMap<(&'static str, [u32; 3]), (u32, f64)>,
}

#[cfg(test)]
impl Profile {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        let count = MOST_STEPS + 1;
        let buffer = |usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("times"),
                size: u64::from(count) * 8,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            queries: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("times"),
                ty: wgpu::QueryType::Timestamp,
                count,
            }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readback: buffer(wgpu::BufferUsages::MAP_READ),
            steps: Vec::new(),
            times: std::collections::BTreeMap::new(),
        }
    }

    fn collect(&mut self, gpu: &Gpu) -> Result<()> {
        let mut ticks = [0_u64; MOST_STEPS as usize + 1];
        crate::solver::read_buffer(gpu, &self.readback, bytemuck::cast_slice_mut(&mut ticks))?;
        for (index, step) in self.steps.drain(..).enumerate() {
            let time = ticks[index + 1].saturating_sub(ticks[index]) as f64;
            let sum = self.times.entry(step).or_default();
            sum.0 += 1;
            sum.1 += time * f64::from(gpu.queue.get_timestamp_period()) / 1.0e6;
        }
        Ok(())
    }
}

/// Collects steps and gives them to the GPU, a few milliseconds at a time.
#[derive(Debug)]
pub(crate) struct Workshop {
    /// Numbers of the steps, one after the other.
    pub(crate) pieces: wgpu::Buffer,
    data: Vec<u8>,
    encoder: Option<wgpu::CommandEncoder>,
    /// Stays open for as many steps as possible, because beginning a new one takes longer than a small step.
    pass: Option<wgpu::ComputePass<'static>>,
    cost: f32,
    /// Cost the GPU does in the wanted time, learned from the pieces before.
    fitting: f32,
    pub(crate) stats: Stats,
    #[cfg(test)]
    pub(crate) profile: Option<Profile>,
}

impl Workshop {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self {
            pieces: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pieces"),
                size: u64::from(STRIDE * MOST_STEPS),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            data: Vec::new(),
            encoder: None,
            pass: None,
            cost: 0.0,
            // Small, because nothing is known about the GPU yet.
            fitting: 1.0e7,
            stats: Stats::default(),
            #[cfg(test)]
            profile: None,
        }
    }

    /// Runs a kernel over a box, split into layers when it is too much at once. `piece.first` is filled in here.
    pub(crate) fn run(
        &mut self,
        gpu: &Gpu,
        kernel: &Kernel,
        groups: [&wgpu::BindGroup; 2],
        [width, height, depth]: [u32; 3],
        piece: PieceUniform,
        beat: &mut dyn FnMut(),
    ) -> Result<()> {
        let across = depth.div_ceil(GROUP);
        let layer_cost = (width * height * GROUP) as f32 * kernel.cost;
        let mut done = 0;
        while done < across {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "not negative, and cut to the number of layers"
            )]
            let room = ((self.fitting - self.cost - STEP_COST).max(0.0) / layer_cost).floor() as u32;
            if (room == 0 && self.cost > 0.0) || self.data.len() >= (STRIDE * MOST_STEPS) as usize {
                self.finish(gpu, beat)?;
                continue;
            }
            let count = room.clamp(1, across - done);
            let offset = self.data.len();
            self.data.extend_from_slice(bytemuck::bytes_of(&PieceUniform {
                first: done * GROUP,
                ..piece
            }));
            self.data.resize(offset + STRIDE as usize, 0);
            #[cfg(test)]
            if self.profile.as_ref().is_some_and(|profile| profile.steps.is_empty()) {
                self.time_step(gpu, None);
            }
            let pass = self.pass(gpu);
            pass.set_pipeline(&kernel.pipeline);
            #[expect(clippy::cast_possible_truncation, reason = "at most 256 times 256")]
            pass.set_bind_group(0, groups[0], &[offset as u32]);
            pass.set_bind_group(1, groups[1], &[]);
            pass.dispatch_workgroups(width.div_ceil(GROUP * kernel.stride), height.div_ceil(GROUP), count);
            #[cfg(test)]
            self.time_step(gpu, Some((kernel.name, [width, height, depth])));
            self.cost += STEP_COST + layer_cost * count as f32;
            done += count;
        }
        Ok(())
    }

    #[cfg(test)]
    fn time_step(&mut self, gpu: &Gpu, step: Option<(&'static str, [u32; 3])>) {
        let Some(mut profile) = self.profile.take() else { return };
        profile.steps.extend(step);
        #[expect(clippy::cast_possible_truncation, reason = "at most as many as there are steps")]
        self.pass(gpu)
            .write_timestamp(&profile.queries, profile.steps.len() as u32);
        self.profile = Some(profile);
    }

    fn pass(&mut self, gpu: &Gpu) -> &mut wgpu::ComputePass<'static> {
        let pass = self.pass.take().unwrap_or_else(|| {
            let descriptor = wgpu::ComputePassDescriptor {
                label: Some("work"),
                timestamp_writes: None,
            };
            self.encoder(gpu).begin_compute_pass(&descriptor).forget_lifetime()
        });
        self.pass.insert(pass)
    }

    /// For copies between the steps.
    pub(crate) fn encoder(&mut self, gpu: &Gpu) -> &mut wgpu::CommandEncoder {
        self.pass = None;
        self.encoder.get_or_insert_with(|| {
            gpu.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("work") })
        })
    }

    /// Gives everything collected to the GPU and waits for it, calling `beat` all the time.
    pub(crate) fn finish(&mut self, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
        self.pass = None;
        #[cfg_attr(not(test), expect(unused_mut, reason = "only the profile changes it"))]
        let Some(mut encoder) = self.encoder.take() else {
            return Ok(());
        };
        if !self.data.is_empty() {
            gpu.queue.write_buffer(&self.pieces, 0, &self.data);
        }
        #[cfg(test)]
        if let Some(profile) = &self.profile {
            encoder.resolve_query_set(&profile.queries, 0..MOST_STEPS + 1, &profile.resolved, 0);
            encoder.copy_buffer_to_buffer(&profile.resolved, 0, &profile.readback, 0, profile.readback.size());
        }
        let time = gpu.run(encoder, beat)?;
        #[cfg(test)]
        if let Some(profile) = &mut self.profile {
            profile.collect(gpu)?;
        }
        self.stats.record(time);
        self.learn(time);
        self.data.clear();
        self.cost = 0.0;
        Ok(())
    }

    fn learn(&mut self, time: Duration) {
        if self.cost <= 0.0 {
            return;
        }
        let fitting = self.cost * TARGET_MS / (time.as_secs_f32() * 1000.0).max(0.05);
        // Shrinks at once, but a small piece says little about larger ones.
        if fitting < self.fitting {
            self.fitting = fitting.max(1.0);
        } else if self.cost > self.fitting * 0.5 {
            self.fitting = fitting.min(self.fitting * 1.5);
        }
    }

    pub(crate) fn take_stats(&mut self) -> Stats {
        std::mem::take(&mut self.stats)
    }
}
