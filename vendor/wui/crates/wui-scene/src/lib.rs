//! Paint contract between the UI and the renderer.
//!
//! A [`Scene`] is an ordered list of primitives in logical pixels plus the scale factor of the target. Everything
//! above the renderer only produces scenes; the window, snapshot tests and board exports all consume them.
//!
//! Text and vector shapes share one representation, [`Outline`]: quadratic curves sorted into bands for the Slug
//! algorithm, so glyphs, icons, arrows and freehand strokes stay sharp at any zoom without rasterizing again.

#![forbid(unsafe_code)]
#![warn(clippy::panic, clippy::expect_used)]

mod color;
mod geometry;
mod image;
mod outline;
mod scene;

pub use color::Color;
pub use geometry::{Corners, Edges, PhysicalSize, Point, Rect, ScaleFactor, Size};
pub use image::{ImageData, ImageId, ImageStream};
pub use kurbo;
pub use outline::{Band, FillRule, Outline, OutlineId, StrokeStyle};
pub use scene::{
    Clip, ClipId, DotGrid, Gradient, ImageDraw, Primitive, Quad, Recording, Scene, Shadow, ShapeDraw, Transform,
};
