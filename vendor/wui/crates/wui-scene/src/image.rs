use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Identity of an [`ImageData`], used by the renderer to cache its texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(u64);

/// Decoded pixels ready for upload.
#[derive(Debug)]
pub struct ImageData {
    id: ImageId,
    /// Differs between the frames of an [`ImageStream`].
    revision: u64,
    is_frame: bool,
    width: u32,
    height: u32,
    /// Premultiplied RGBA, row by row.
    pixels: Vec<u8>,
}

impl ImageData {
    /// Wraps straight-alpha RGBA pixels; `None` when the length does not match the size or the image is empty.
    pub fn from_rgba(width: u32, height: u32, mut pixels: Vec<u8>) -> Option<Arc<Self>> {
        if !fits(width, height, &pixels) {
            return None;
        }
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel = u8::try_from(u16::from(*channel) * alpha / 255).unwrap_or(u8::MAX);
            }
        }
        Some(Arc::new(Self {
            id: ImageId(next_number()),
            revision: 0,
            is_frame: false,
            width,
            height,
            pixels,
        }))
    }

    /// Identity for caching.
    pub fn id(&self) -> ImageId {
        self.id
    }

    /// Tells the frames of an [`ImageStream`] apart, which share their identity.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether another picture will soon take the place of this one, so preparing smaller versions is not worth it.
    pub fn is_frame(&self) -> bool {
        self.is_frame
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Premultiplied RGBA pixels.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

/// Pictures that take each other's place, such as the frames of a video. They share one texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageStream(ImageId);

impl ImageStream {
    /// Creates a stream without frames.
    #[expect(clippy::new_without_default, reason = "every stream is different")]
    pub fn new() -> Self {
        Self(ImageId(next_number()))
    }

    /// Wraps the RGBA pixels of an opaque frame; `None` when the length does not match the size or the frame is empty.
    pub fn frame(self, width: u32, height: u32, pixels: Vec<u8>) -> Option<Arc<ImageData>> {
        fits(width, height, &pixels).then(|| {
            Arc::new(ImageData {
                id: self.0,
                revision: next_number(),
                is_frame: true,
                width,
                height,
                pixels,
            })
        })
    }
}

fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn fits(width: u32, height: u32, pixels: &[u8]) -> bool {
    let expected = usize::try_from(u64::from(width) * u64::from(height) * 4).unwrap_or(0);
    expected != 0 && pixels.len() == expected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_share_an_identity_but_not_a_revision() {
        let stream = ImageStream::new();
        let first = stream.frame(1, 1, vec![1, 2, 3, 255]).expect("fits");
        let second = stream.frame(1, 1, vec![4, 5, 6, 255]).expect("fits");
        assert_eq!(first.id(), second.id());
        assert_ne!(first.revision(), second.revision());
        assert!(stream.frame(2, 1, vec![0; 4]).is_none());
        assert_ne!(first.id(), ImageStream::new().0);
    }
}
