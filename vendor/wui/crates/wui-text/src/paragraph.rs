use std::ops::Range;
use std::rc::Rc;

use wui_scene::{Color, Point, Rect, Scene, Size};

use crate::ShapedLine;

/// What happens to text wider than the available space.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// Break between words, or inside a word that does not fit on its own.
    #[default]
    Words,
    /// Keep every hard line on one line.
    None,
    /// Keep one line and end it with an ellipsis when it does not fit.
    Ellipsis,
}

/// One visual line of a [`Paragraph`].
#[derive(Debug, Clone)]
pub struct ParagraphLine {
    /// The glyphs; their indices are relative to the start of [`range`](Self::range).
    pub line: Rc<ShapedLine>,
    /// Bytes of the paragraph shown on this line, without the line break.
    pub range: Range<usize>,
    /// Width without spaces at the end, which do not count when the line is centered.
    pub visible_width: f32,
}

/// Text broken into lines.
#[derive(Debug, Clone)]
pub struct Paragraph {
    pub(crate) lines: Vec<ParagraphLine>,
    pub(crate) line_height: f32,
    pub(crate) width: f32,
}

impl Paragraph {
    /// The visual lines from top to bottom; there is always at least one.
    pub fn lines(&self) -> &[ParagraphLine] {
        &self.lines
    }

    /// Distance between the tops of two lines.
    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    /// Size of the text.
    pub fn size(&self) -> Size {
        Size::new(self.width, self.line_height * self.lines.len() as f32)
    }

    /// Number of the visual line holding the caret at `index`.
    pub fn line_for_index(&self, index: usize) -> usize {
        self.lines
            .partition_point(|line| line.range.start <= index)
            .saturating_sub(1)
    }

    /// Top-left corner of the caret at `index`, relative to the paragraph.
    pub fn caret(&self, index: usize) -> Point {
        let number = self.line_for_index(index);
        let x = self.lines.get(number).map_or(0.0, |line| {
            line.line.x_for_index(index.saturating_sub(line.range.start))
        });
        Point::new(x, number as f32 * self.line_height)
    }

    /// The caret position closest to `point`, relative to the paragraph.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the number of lines"
    )]
    pub fn index_for_point(&self, point: Point) -> usize {
        let number = (point.y / self.line_height).floor().max(0.0) as usize;
        let number = number.min(self.lines.len().saturating_sub(1));
        self.lines
            .get(number)
            .map_or(0, |line| line.range.start + line.line.index_for_x(point.x))
    }

    /// Rectangles covering the bytes in `range`, relative to the paragraph.
    pub fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        let mut rects = Vec::new();
        for (number, line) in self.lines.iter().enumerate() {
            if range.start > line.range.end || range.end < line.range.start || range.is_empty() {
                continue;
            }
            let start = range.start.max(line.range.start) - line.range.start;
            let end = range.end.min(line.range.end) - line.range.start;
            let left = line.line.x_for_index(start);
            let mut right = line.line.x_for_index(end);
            if range.end > line.range.end {
                // Show that the line break is selected too.
                right += self.line_height * 0.25;
            }
            if right > left {
                rects.push(Rect::new(
                    left,
                    number as f32 * self.line_height,
                    right - left,
                    self.line_height,
                ));
            }
        }
        rects
    }

    /// How far the line at height `y` is moved to the right when aligned in `width`; see [`paint`](Self::paint).
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the number of lines"
    )]
    pub fn line_offset(&self, y: f32, (width, align): (f32, f32)) -> f32 {
        let number = (y / self.line_height).floor().max(0.0) as usize;
        let number = number.min(self.lines.len().saturating_sub(1));
        let line = self.lines.get(number);
        line.map_or(0.0, |line| ((width - line.visible_width) * align).max(0.0))
    }

    /// Draws the text enlarged by `zoom` without rounding to pixels, for surfaces that can be zoomed. `width` is the
    /// width before enlarging.
    pub fn paint_zoomed(
        &self,
        scene: &mut Scene,
        origin: Point,
        (width, align): (f32, f32),
        zoom: f32,
        color: Color,
        colors: &[(Range<usize>, Color)],
    ) {
        for (number, line) in self.lines.iter().enumerate() {
            let left = ((width - line.visible_width) * align).max(0.0);
            let baseline = line.line.baseline(number as f32 * self.line_height, self.line_height);
            let start = Point::new(origin.x + left * zoom, origin.y + baseline * zoom);
            let first = line.range.start;
            let local: Vec<(Range<usize>, Color)> = colors
                .iter()
                .filter(|(range, _)| range.end > first && range.start < line.range.end)
                .map(|(range, color)| (range.start.saturating_sub(first)..range.end - first, *color))
                .collect();
            line.line.paint_glyphs(scene, start, zoom, color, &local);
        }
    }

    /// Draws the text with its top-left corner at `origin`; `align` 0 is left, 0.5 centered and 1 right in `width`.
    pub fn paint(
        &self,
        scene: &mut Scene,
        origin: Point,
        (width, align): (f32, f32),
        color: Color,
        colors: &[(Range<usize>, Color)],
    ) {
        for (number, line) in self.lines.iter().enumerate() {
            let top = origin.y + number as f32 * self.line_height;
            let left = origin.x + ((width - line.visible_width) * align).max(0.0);
            if colors.is_empty() {
                line.line
                    .paint(scene, Point::new(left, top), self.line_height, color, &[]);
                continue;
            }
            let start = line.range.start;
            let local: Vec<(Range<usize>, Color)> = colors
                .iter()
                .filter(|(range, _)| range.end > start && range.start < line.range.end)
                .map(|(range, color)| (range.start.saturating_sub(start)..range.end - start, *color))
                .collect();
            line.line
                .paint(scene, Point::new(left, top), self.line_height, color, &local);
        }
    }
}

/// Byte offsets where a line may be broken, after spaces and around ideographs.
pub(crate) fn break_opportunities(text: &str) -> Vec<usize> {
    let mut breaks = Vec::new();
    let mut previous: Option<char> = None;
    for (index, character) in text.char_indices() {
        if let Some(previous) = previous {
            let after_space = previous.is_whitespace() && !character.is_whitespace();
            let after_dash = matches!(previous, '-' | '/' | '–' | '—') && character.is_alphanumeric();
            if after_space || after_dash || is_ideograph(previous) || is_ideograph(character) {
                breaks.push(index);
            }
        }
        previous = Some(character);
    }
    breaks
}

fn is_ideograph(character: char) -> bool {
    matches!(u32::from(character), 0x2e80..=0x2fff | 0x3040..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff)
}
