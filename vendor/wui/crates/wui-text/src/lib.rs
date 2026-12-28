//! Fonts, shaping, line layout and glyph outlines.
//!
//! [`TextSystem`] finds fonts, shapes text with harfrust and turns glyphs into [`wui_scene::Outline`]s once. Font
//! size only scales the outline when it is drawn, so one outline serves every size and zoom level.

#![forbid(unsafe_code)]
#![warn(clippy::panic, clippy::expect_used)]

mod face;
mod line;
mod paragraph;
mod system;

pub use line::{Glyph, GlyphKind, ShapedLine};
pub use paragraph::{Paragraph, ParagraphLine, Wrap};
pub use system::{FontFamily, FontSpan, TextStyle, TextSystem};
