use std::collections::HashMap;

use wui_scene::{ImageData, ImageId};

use crate::gpu::Gpu;

/// Frames a texture is kept after its last use.
const KEEP_FRAMES: u64 = 240;

#[derive(Debug)]
struct Entry {
    group: wgpu::BindGroup,
    texture: wgpu::Texture,
    revision: u64,
    used: u64,
}

/// Textures of the pictures on screen, each with its own bind group.
#[derive(Debug)]
pub(crate) struct TextureCache {
    pub(crate) layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    entries: HashMap<ImageId, Entry>,
    blank: wgpu::BindGroup,
    frame: u64,
}

impl TextureCache {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        let layout = gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wui picture layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wui picture sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let (_, blank) = upload(gpu, &layout, &sampler, (1, 1), &[0; 4], false);
        Self {
            layout,
            sampler,
            entries: HashMap::new(),
            blank,
            frame: 0,
        }
    }

    pub(crate) fn begin_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        self.entries.retain(|_, entry| entry.used + KEEP_FRAMES > frame);
    }

    /// Uploads the picture unless it is already there.
    pub(crate) fn prepare(&mut self, gpu: &Gpu, image: &ImageData) {
        if let Some(entry) = self.entries.get_mut(&image.id()) {
            entry.used = self.frame;
            if entry.revision == image.revision() {
                return;
            }
            // The next frame of a video goes into the same texture.
            if entry.texture.size() == extent(image.width(), image.height()) && entry.texture.mip_level_count() == 1 {
                entry.revision = image.revision();
                write(gpu, &entry.texture, 0, (image.width(), image.height()), image.pixels());
                return;
            }
        }
        let limit = gpu.device.limits().max_texture_dimension_2d;
        if image.width() > limit || image.height() > limit {
            tracing::warn!(
                width = image.width(),
                height = image.height(),
                "picture is too large to draw"
            );
            return;
        }
        let size = (image.width(), image.height());
        let has_levels = !image.is_frame();
        let (texture, group) = upload(gpu, &self.layout, &self.sampler, size, image.pixels(), has_levels);
        self.entries.insert(
            image.id(),
            Entry {
                group,
                texture,
                revision: image.revision(),
                used: self.frame,
            },
        );
    }

    /// Bind group of a prepared picture, or an empty one.
    pub(crate) fn group(&self, id: Option<ImageId>) -> &wgpu::BindGroup {
        id.and_then(|id| self.entries.get(&id))
            .map_or(&self.blank, |entry| &entry.group)
    }
}

fn upload(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    (width, height): (u32, u32),
    pixels: &[u8],
    has_levels: bool,
) -> (wgpu::Texture, wgpu::BindGroup) {
    let levels = if has_levels { width.max(height).ilog2() + 1 } else { 1 };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wui picture"),
        size: extent(width, height),
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let (mut width, mut height) = (width, height);
    let mut current = std::borrow::Cow::Borrowed(pixels);
    for level in 0..levels {
        write(gpu, &texture, level, (width, height), &current);
        if level + 1 < levels {
            current = std::borrow::Cow::Owned(half(&current, width, height));
            (width, height) = ((width / 2).max(1), (height / 2).max(1));
        }
    }
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wui picture"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    (texture, group)
}

fn write(gpu: &Gpu, texture: &wgpu::Texture, level: u32, (width, height): (u32, u32), pixels: &[u8]) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        extent(width, height),
    );
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

/// Averages blocks of four pixels.
fn half(pixels: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (new_width, new_height) = ((width / 2).max(1), (height / 2).max(1));
    let mut result = Vec::with_capacity((new_width * new_height * 4) as usize);
    for y in 0..new_height {
        for x in 0..new_width {
            for channel in 0..4 {
                let sample = |dx: u32, dy: u32| {
                    let column = (x * 2 + dx).min(width - 1);
                    let row = (y * 2 + dy).min(height - 1);
                    u32::from(pixels[((row * width + column) * 4 + channel) as usize])
                };
                let sum = sample(0, 0) + sample(1, 0) + sample(0, 1) + sample(1, 1);
                result.push(u8::try_from((sum + 2) / 4).unwrap_or(u8::MAX));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halving_averages_and_keeps_thin_pictures() {
        let pixels = [0, 0, 0, 0, 100, 100, 100, 100, 0, 0, 0, 0, 100, 100, 100, 100];
        assert_eq!(half(&pixels, 2, 2), [50; 4]);
        assert_eq!(half(&pixels, 4, 1).len(), 8);
    }
}
