//! Draws a [`wui_scene::Scene`] with wgpu.
//!
//! Everything goes through one pipeline and, except for pictures, one instanced draw call. Rectangles and shadows are
//! computed from distance functions; glyphs, icons and drawings use the Slug algorithm, which evaluates curves directly
//! in the fragment shader, so nothing is rasterized ahead of time and every zoom level is sharp.

#![deny(unsafe_code)]
#![warn(clippy::panic, clippy::expect_used)]

mod curves;
mod gpu;
mod renderer;
#[cfg(windows)]
mod room;
mod snapshot;
mod textures;

pub use gpu::{Error, Gpu, WindowSurface};
pub use renderer::{FrameStats, Renderer};
pub use snapshot::Snapshot;
