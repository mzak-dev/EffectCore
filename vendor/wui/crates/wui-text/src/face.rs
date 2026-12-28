use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use harfrust::Font;
use harfrust::font::glyph::bitmap::Pixels;
use harfrust::font::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use harfrust::font::metrics::LineBox;
use kurbo::{Affine, BezPath, Point};
use wui_scene::{FillRule, ImageData, Outline, Rect};

use crate::line::GlyphKind;

/// Strike size to decode color glyphs at; large enough for a board at normal zoom.
const EMOJI_PPEM: f32 = 96.0;

/// Vertical metrics relative to the font size.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FaceMetrics {
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
}

/// One font instance with its glyphs in the form the renderer draws.
pub(crate) struct Face {
    pub(crate) font: Font,
    pub(crate) metrics: FaceMetrics,
    skew: Option<f32>,
    glyphs: HashMap<u32, Option<GlyphKind>>,
}

struct Pen(BezPath);

impl PathSink for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(point(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(point(x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(point(cx, cy), point(x, y));
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.curve_to(point(ax, ay), point(bx, by), point(x, y));
    }

    fn close(&mut self) {
        self.0.close_path();
    }
}

fn point(x: f32, y: f32) -> Point {
    Point::new(f64::from(x), f64::from(y))
}

impl Face {
    pub(crate) fn new(font: Font, skew: Option<f32>) -> Self {
        let metrics = font.metrics();
        let units = f32::from(metrics.units_per_em);
        let line = |line: LineBox| FaceMetrics {
            ascent: line.ascender.to_f32() / units,
            descent: -line.descender.to_f32() / units,
        };
        let metrics = metrics
            .hhea_line
            .filter(|line| line.ascender.to_f32() > 0.0)
            .or(metrics.typo_line)
            .map_or(
                FaceMetrics {
                    ascent: 0.8,
                    descent: 0.2,
                },
                line,
            );
        Self {
            font,
            metrics,
            skew,
            glyphs: HashMap::new(),
        }
    }

    pub(crate) fn has_glyph(&self, character: char) -> bool {
        self.font.charmap().map_unicode(character).is_some()
    }

    /// The drawable form of a glyph, in units of the font size with `y` pointing down; `None` for blanks.
    pub(crate) fn glyph(&mut self, id: u32) -> Option<GlyphKind> {
        if let Some(known) = self.glyphs.get(&id) {
            return known.clone();
        }
        let kind = self.outline(id).or_else(|| self.bitmap(id));
        self.glyphs.insert(id, kind.clone());
        kind
    }

    fn outline(&self, id: u32) -> Option<GlyphKind> {
        let outlines = self.font.outline_glyphs();
        let glyph = outlines.get(id.into())?;
        let mut pen = Pen(BezPath::new());
        glyph
            .draw(&DrawOptions::default(), DrawMemory::default(), &mut pen)
            .ok()?;
        let units = f64::from(self.font.units_per_em());
        let mut transform = Affine::scale_non_uniform(1.0 / units, -1.0 / units);
        if let Some(degrees) = self.skew {
            transform *= Affine::skew(f64::from(degrees).to_radians().tan(), 0.0);
        }
        pen.0.apply_affine(transform);
        Outline::from_path(&pen.0, FillRule::NonZero).map(GlyphKind::Outline)
    }

    fn bitmap(&self, id: u32) -> Option<GlyphKind> {
        let glyph = self.font.bitmap_strikes().select_bitmap(id.into(), Some(EMOJI_PPEM))?;
        let Pixels::Png(data) = glyph.pixels() else {
            return None;
        };
        let image = decode_png(data)?;
        let extents = glyph.extents();
        let units = f32::from(self.font.units_per_em());
        let rect = Rect::new(
            extents.x_bearing / units,
            -extents.y_bearing / units,
            extents.width / units,
            extents.height.abs() / units,
        );
        Some(GlyphKind::Image { image, rect })
    }
}

fn decode_png(data: &[u8]) -> Option<Arc<ImageData>> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    if info.color_type == png::ColorType::GrayscaleAlpha {
        pixels = pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|[gray, alpha]| [*gray, *gray, *gray, *alpha])
            .collect();
    }
    ImageData::from_rgba(info.width, info.height, pixels)
}
