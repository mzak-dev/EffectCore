use std::io::Write;

use wui_scene::{PhysicalSize, Scene};

use crate::gpu::{Error, Gpu};
use crate::renderer::{FrameStats, Renderer};

/// Pixels of a drawn scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Rows of RGBA pixels with premultiplied alpha.
    pub pixels: Vec<u8>,
}

impl Snapshot {
    /// Color of one pixel.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let start = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels
            .get(start..start + 4)
            .and_then(|pixel| pixel.try_into().ok())
            .unwrap_or_default()
    }

    /// Writes the picture as PNG.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when writing fails.
    pub fn write_png(&self, output: impl Write) -> Result<(), Error> {
        let mut encoder = png::Encoder::new(output, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        writer.finish()?;
        Ok(())
    }
}

impl Renderer {
    fn target(&self, gpu: &Gpu, size: wgpu::Extent3d) -> wgpu::Texture {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wui snapshot"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    /// Draws a scene without a window and throws the result away; for measurements.
    pub fn draw_offscreen(&mut self, gpu: &Gpu, scene: &Scene) -> FrameStats {
        let size = PhysicalSize::from_logical(scene.size(), scene.scale());
        let extent = wgpu::Extent3d {
            width: size.width.max(1),
            height: size.height.max(1),
            depth_or_array_layers: 1,
        };
        let view = self
            .target(gpu, extent)
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wui offscreen"),
        });
        let stats = self.encode(gpu, scene, &mut encoder, &view, (extent.width, extent.height));
        gpu.queue.submit([encoder.finish()]);
        stats
    }

    /// Draws a scene without a window and returns the pixels.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when the pixels cannot be copied back.
    pub fn snapshot(&mut self, gpu: &Gpu, scene: &Scene) -> Result<Snapshot, Error> {
        let size = PhysicalSize::from_logical(scene.size(), scene.scale());
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let (width, height) = (size.width.clamp(1, limit), size.height.clamp(1, limit));
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.target(gpu, extent);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wui snapshot pixels"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wui snapshot"),
        });
        self.encode(gpu, scene, &mut encoder, &view, (width, height));
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(height),
                },
            },
            extent,
        );
        gpu.queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            // The receiver only goes away when waiting has already failed.
            let _ = sender.send(result);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| Error::Readback(error.to_string()))?;
        receiver
            .recv()
            .map_err(|error| Error::Readback(error.to_string()))?
            .map_err(|error| Error::Readback(error.to_string()))?;
        let data = buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|error| Error::Readback(error.to_string()))?;
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for row in data.chunks_exact(stride as usize) {
            pixels.extend_from_slice(&row[..width as usize * 4]);
        }
        if self.format() == wgpu::TextureFormat::Bgra8Unorm {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        Ok(Snapshot { width, height, pixels })
    }
}
