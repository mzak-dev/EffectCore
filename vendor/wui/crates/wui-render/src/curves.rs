use std::collections::HashMap;

use wgpu::BufferUsages;
use wui_scene::{FillRule, Outline, OutlineId};

use crate::gpu::Gpu;

/// Curve data above this size is thrown away and rebuilt from the outlines that are still in use.
const BUDGET_BYTES: usize = 24 * 1024 * 1024;

/// Where an outline lives in the GPU buffers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OutlineSlot {
    pub(crate) curves: u32,
    pub(crate) bands: u32,
    /// Horizontal band count, vertical band count and fill rule.
    pub(crate) layout: u32,
}

/// A storage buffer that grows and only uploads what was added.
#[derive(Debug)]
pub(crate) struct GrowingBuffer<T> {
    label: &'static str,
    buffer: wgpu::Buffer,
    data: Vec<T>,
    uploaded: usize,
}

impl<T: bytemuck::Pod> GrowingBuffer<T> {
    pub(crate) fn new(gpu: &Gpu, label: &'static str, capacity: usize) -> Self {
        Self {
            label,
            buffer: create(gpu, label, capacity * size_of::<T>()),
            data: Vec::new(),
            uploaded: 0,
        }
    }

    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub(crate) fn data(&mut self) -> &mut Vec<T> {
        &mut self.data
    }

    pub(crate) fn clear(&mut self) {
        self.data.clear();
        self.uploaded = 0;
    }

    /// Sends new entries to the GPU; returns whether the buffer was replaced by a larger one.
    pub(crate) fn upload(&mut self, gpu: &Gpu) -> bool {
        if self.uploaded == self.data.len() {
            return false;
        }
        let needed = self.data.len() * size_of::<T>();
        let grown = needed as u64 > self.buffer.size();
        if grown {
            self.buffer = create(gpu, self.label, needed.next_power_of_two());
            self.uploaded = 0;
        }
        let offset = (self.uploaded * size_of::<T>()) as u64;
        gpu.queue
            .write_buffer(&self.buffer, offset, bytemuck::cast_slice(&self.data[self.uploaded..]));
        self.uploaded = self.data.len();
        grown
    }
}

fn create(gpu: &Gpu, label: &'static str, size: usize) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: BufferUsages::STORAGE | BufferUsages::VERTEX | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Outlines uploaded to the GPU.
#[derive(Debug)]
pub(crate) struct CurveCache {
    pub(crate) points: GrowingBuffer<[f32; 2]>,
    pub(crate) bands: GrowingBuffer<u32>,
    slots: HashMap<OutlineId, OutlineSlot>,
}

impl CurveCache {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self {
            points: GrowingBuffer::new(gpu, "wui curve points", 64 * 1024),
            bands: GrowingBuffer::new(gpu, "wui curve bands", 64 * 1024),
            slots: HashMap::new(),
        }
    }

    /// Makes room when moving shapes have filled the cache with outlines nobody uses anymore.
    pub(crate) fn begin_frame(&mut self) {
        let used = self.points.data.len() * size_of::<[f32; 2]>() + self.bands.data.len() * size_of::<u32>();
        if used > BUDGET_BYTES {
            self.points.clear();
            self.bands.clear();
            self.slots.clear();
        }
    }

    #[expect(clippy::cast_possible_truncation, reason = "buffers stay far below 4 GiB")]
    pub(crate) fn slot(&mut self, outline: &Outline) -> OutlineSlot {
        // HOT PATH: runs for every glyph in every frame; only the first use of an outline copies data.
        if let Some(slot) = self.slots.get(&outline.id()) {
            return *slot;
        }
        let points = self.points.data();
        let first_point = points.len() as u32;
        points.extend(outline.curves().iter().flatten());
        let bands = self.bands.data();
        let first_band = bands.len() as u32;
        let (horizontal, vertical) = (outline.horizontal_bands(), outline.vertical_bands());
        let first_index = first_band + 2 * (horizontal.len() + vertical.len()) as u32;
        for band in horizontal.iter().chain(vertical) {
            bands.extend([first_index + band.start, band.len]);
        }
        bands.extend(outline.indices().iter().map(|curve| first_point + curve * 3));
        let even_odd = u32::from(outline.fill_rule() == FillRule::EvenOdd);
        let slot = OutlineSlot {
            curves: first_point,
            bands: first_band,
            layout: horizontal.len() as u32 | (vertical.len() as u32) << 8 | even_odd << 16,
        };
        self.slots.insert(outline.id(), slot);
        slot
    }
}
