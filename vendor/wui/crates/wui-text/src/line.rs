use std::ops::Range;
use std::sync::Arc;

use wui_scene::{Color, ImageData, ImageDraw, Outline, Point, Primitive, Rect, Scene, ShapeDraw};

/// What a glyph looks like, in units of the font size with `y` pointing down from the baseline.
#[derive(Debug, Clone)]
pub enum GlyphKind {
    /// A filled shape in the text color.
    Outline(Arc<Outline>),
    /// A color picture such as an emoji.
    Image {
        /// The pixels.
        image: Arc<ImageData>,
        /// Where they go relative to the glyph origin.
        rect: Rect,
    },
}

/// One positioned glyph of a [`ShapedLine`].
#[derive(Debug, Clone)]
pub struct Glyph {
    /// Byte offset in the text of the cluster this glyph belongs to.
    pub index: usize,
    /// Position relative to the start of the baseline.
    pub position: Point,
    /// What to draw.
    pub kind: GlyphKind,
}

/// A place where the caret can stand.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stop {
    pub(crate) index: usize,
    pub(crate) x: f32,
}

/// A single line of shaped text.
#[derive(Debug, Clone)]
pub struct ShapedLine {
    pub(crate) font_size: f32,
    pub(crate) width: f32,
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
    pub(crate) glyphs: Vec<Glyph>,
    /// Sorted by index; the last one is the end of the text.
    pub(crate) stops: Vec<Stop>,
}

impl ShapedLine {
    /// Advance width of the whole line.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Distance from the baseline to the top of the tallest font used.
    pub fn ascent(&self) -> f32 {
        self.ascent
    }

    /// Distance from the baseline to the bottom of the deepest font used.
    pub fn descent(&self) -> f32 {
        self.descent
    }

    /// Glyphs in visual order.
    pub fn glyphs(&self) -> &[Glyph] {
        &self.glyphs
    }

    /// Length of the text in bytes.
    pub fn len(&self) -> usize {
        self.stops.last().map_or(0, |stop| stop.index)
    }

    /// Whether the line has no text.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Horizontal position of the caret before the byte at `index`.
    pub fn x_for_index(&self, index: usize) -> f32 {
        let position = self.stops.partition_point(|stop| stop.index < index);
        self.stops.get(position).map_or(self.width, |stop| stop.x)
    }

    /// The caret position closest to `x`.
    pub fn index_for_x(&self, x: f32) -> usize {
        self.stops
            .iter()
            .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
            .map_or(0, |stop| stop.index)
    }

    /// The character cell under `x`, or `None` outside the text.
    pub fn index_under_x(&self, x: f32) -> Option<usize> {
        if x < 0.0 || x >= self.width {
            return None;
        }
        self.stops
            .windows(2)
            .find(|pair| x >= pair[0].x && x < pair[1].x)
            .map(|pair| pair[0].index)
    }

    /// Baseline that centers the line in a row of `line_height` starting at `top`.
    pub fn baseline(&self, top: f32, line_height: f32) -> f32 {
        top + (line_height - self.ascent - self.descent) * 0.5 + self.ascent
    }

    /// Draws the line with its top at `origin`, vertically centered in `line_height`.
    ///
    /// `colors` override `color` for byte ranges; they must be sorted and must not overlap.
    pub fn paint(
        &self,
        scene: &mut Scene,
        origin: Point,
        line_height: f32,
        color: Color,
        colors: &[(Range<usize>, Color)],
    ) {
        let baseline = scene.scale().snap(self.baseline(origin.y, line_height));
        self.paint_glyphs(scene, Point::new(origin.x, baseline), 1.0, color, colors);
    }

    /// Draws the glyphs enlarged by `zoom` around the start of the baseline.
    pub(crate) fn paint_glyphs(
        &self,
        scene: &mut Scene,
        start: Point,
        zoom: f32,
        color: Color,
        colors: &[(Range<usize>, Color)],
    ) {
        // HOT PATH: runs for every visible line in every frame.
        let font_size = self.font_size * zoom;
        let clip = scene.clip().rect;
        let mut span = 0;
        for glyph in &self.glyphs {
            let x = start.x + glyph.position.x * zoom;
            if x > clip.right() || x + font_size * 4.0 < clip.x {
                continue;
            }
            while colors.get(span).is_some_and(|(range, _)| range.end <= glyph.index) {
                span += 1;
            }
            // Right-to-left text visits indices backwards.
            while span > 0 && colors.get(span - 1).is_some_and(|(range, _)| glyph.index < range.end) {
                span -= 1;
            }
            let color = colors
                .get(span)
                .filter(|(range, _)| range.contains(&glyph.index))
                .map_or(color, |(_, color)| *color);
            let position = Point::new(x, start.y + glyph.position.y * zoom);
            match &glyph.kind {
                GlyphKind::Outline(outline) => scene.push(Primitive::Shape(ShapeDraw {
                    outline: Arc::clone(outline),
                    origin: position,
                    scale: font_size,
                    color,
                    embolden: 0.0,
                })),
                GlyphKind::Image { image, rect } => scene.push(Primitive::Image(ImageDraw {
                    image: Arc::clone(image),
                    rect: Rect::new(
                        position.x + rect.x * font_size,
                        position.y + rect.y * font_size,
                        rect.width * font_size,
                        rect.height * font_size,
                    ),
                    radius: 0.0,
                    opacity: color.a,
                })),
            }
        }
    }
}
