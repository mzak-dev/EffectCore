//! What the engine does wrong when a test asks for it.

use std::time::Duration;

use color_eyre::eyre::Result;
use effectcore_protocol::DebugCommand;

use crate::gpu::Gpu;
use crate::renderer::{bind, layout_entry, pipeline, storage_binding, uniform_binding};

/// How long the piece of work for the GPU should take. Windows resets a GPU after two seconds.
const LONG_JOB_MS: f32 = 1000.0;
/// Enough to keep every part of a large GPU busy.
const GROUPS: u32 = 16_384;

pub(crate) fn misbehave(command: DebugCommand, gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<()> {
    tracing::warn!(?command, "misbehaving on request");
    match command {
        #[expect(clippy::infinite_loop, reason = "hanging is what was asked for")]
        DebugCommand::HangCpu => loop {
            std::hint::spin_loop();
        },
        DebugCommand::LongGpuJob => {
            let time = long_gpu_job(gpu, beat)?;
            tracing::info!(?time, "the long job is done");
        }
        DebugCommand::Crash => std::process::abort(),
        other => tracing::error!(?other, "unknown debug command"),
    }
    Ok(())
}

fn long_gpu_job(gpu: &Gpu, beat: &mut dyn FnMut()) -> Result<Duration> {
    let device = &gpu.device;
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("burn layout"),
        entries: &[layout_entry(0, uniform_binding()), layout_entry(1, storage_binding())],
    });
    let burn = pipeline(device, "burn", include_str!("shaders/burn.wgsl"), &[&layout]);
    let buffer = |label, size, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let uniform = buffer(
        "burn size",
        16,
        wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    );
    let result = buffer("burn result", 4096, wgpu::BufferUsages::STORAGE);
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("burn"),
        layout: &layout,
        entries: &[
            bind(0, uniform.as_entire_binding()),
            bind(1, result.as_entire_binding()),
        ],
    });
    let mut run = |rounds: u32| {
        gpu.queue
            .write_buffer(&uniform, 0, bytemuck::cast_slice(&[rounds, 0, 0, 0]));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("burn") });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("burn"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&burn);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(GROUPS, 1, 1);
        }
        gpu.run(encoder, beat)
    };
    // Short pieces tell how fast this GPU is, so that the long one stays far below the limit of Windows.
    let mut rounds = 64;
    let mut time = run(rounds)?;
    while time < Duration::from_millis(60) && rounds < 1 << 24 {
        rounds *= 2;
        time = run(rounds)?;
    }
    let factor = (LONG_JOB_MS / (time.as_secs_f32() * 1000.0)).clamp(1.0, 20.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "at most 20 times 2^24"
    )]
    let rounds = (rounds as f32 * factor).round() as u32;
    run(rounds)
}
