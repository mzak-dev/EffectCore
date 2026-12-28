use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kurbo::{BezPath, Cap, CubicBez, Join, ParamCurve, PathEl, Point as CurvePoint, Stroke, StrokeOpts};

use crate::Rect;

/// Identity of an [`Outline`], used by the renderer to cache its curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutlineId(u64);

/// Which areas of overlapping contours are filled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FillRule {
    /// Filled where contours wind around a point at least once.
    #[default]
    NonZero,
    /// Filled where contours cross an odd number of times.
    EvenOdd,
}

/// How a line is drawn when it is turned into an outline.
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    /// Line width.
    pub width: f32,
    /// Lengths of dashes and gaps; empty for a solid line.
    pub dash: Vec<f32>,
}

impl StrokeStyle {
    /// A solid line with round caps and joins.
    pub const fn solid(width: f32) -> Self {
        Self {
            width,
            dash: Vec::new(),
        }
    }
}

/// The curves crossing one horizontal or vertical strip of an outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    /// First entry in [`Outline::indices`].
    pub start: u32,
    /// Number of entries.
    pub len: u32,
}

/// A filled vector shape prepared for the Slug algorithm.
///
/// The shape is a list of quadratic curves; `[p1, p2, p2]` encodes a straight line. Curves are sorted into horizontal
/// and vertical bands, so the shader only looks at the few curves near a pixel.
#[derive(Debug)]
pub struct Outline {
    id: OutlineId,
    bounds: Rect,
    curves: Vec<[[f32; 2]; 3]>,
    indices: Vec<u32>,
    horizontal: Vec<Band>,
    vertical: Vec<Band>,
    fill_rule: FillRule,
}

/// More bands than this cost memory without making the shader measurably cheaper.
const MAX_BANDS: usize = 64;
/// Curves per band the band count aims for.
const CURVES_PER_BAND: usize = 3;
/// How far a cubic may be from its quadratic approximation, relative to the outline size.
const CUBIC_TOLERANCE: f64 = 1.0 / 4096.0;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

impl Outline {
    /// Builds an outline from a path; `None` when the path encloses nothing.
    pub fn from_path(path: &BezPath, fill_rule: FillRule) -> Option<Arc<Self>> {
        let curves = flatten_to_quads(path);
        let bounds = bounds_of(&curves)?;
        // A band edge exactly on a control point must see the curve from both sides.
        let overlap = bounds.width.max(bounds.height) / 1024.0;
        let count = band_count(curves.len());
        let mut indices = Vec::with_capacity(curves.len() * 4);
        let horizontal = build_bands(&curves, 1, (bounds.y, bounds.height), count, overlap, &mut indices);
        let vertical = build_bands(&curves, 0, (bounds.x, bounds.width), count, overlap, &mut indices);
        Some(Arc::new(Self {
            id: OutlineId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            bounds,
            curves,
            indices,
            horizontal,
            vertical,
            fill_rule,
        }))
    }

    /// Builds the outline of a stroked line.
    pub fn from_stroke(path: &BezPath, style: &StrokeStyle) -> Option<Arc<Self>> {
        let mut stroke = Stroke::new(f64::from(style.width))
            .with_caps(Cap::Round)
            .with_join(Join::Round);
        if !style.dash.is_empty() {
            stroke = stroke.with_dashes(0.0, style.dash.iter().map(|length| f64::from(*length)));
        }
        let tolerance = (f64::from(style.width) * 0.01).clamp(0.002, 0.1);
        let outline = kurbo::stroke(path.iter(), &stroke, &StrokeOpts::default(), tolerance);
        Self::from_path(&outline, FillRule::NonZero)
    }

    /// Builds a filled outline from SVG path data, such as an icon.
    pub fn from_svg(data: &str) -> Option<Arc<Self>> {
        Self::from_path(&BezPath::from_svg(data).ok()?, FillRule::NonZero)
    }

    /// Builds a stroked outline from SVG path data.
    pub fn from_svg_stroke(data: &str, width: f32) -> Option<Arc<Self>> {
        Self::from_stroke(&BezPath::from_svg(data).ok()?, &StrokeStyle::solid(width))
    }

    /// Identity for caching.
    pub fn id(&self) -> OutlineId {
        self.id
    }

    /// The area covered by control points, in the units of the source path.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Control points of every curve.
    pub fn curves(&self) -> &[[[f32; 2]; 3]] {
        &self.curves
    }

    /// Curve numbers referenced by the bands.
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// Bands of equal height from top to bottom of [`bounds`](Self::bounds).
    pub fn horizontal_bands(&self) -> &[Band] {
        &self.horizontal
    }

    /// Bands of equal width from left to right of [`bounds`](Self::bounds).
    pub fn vertical_bands(&self) -> &[Band] {
        &self.vertical
    }

    /// Fill rule of the shape.
    pub fn fill_rule(&self) -> FillRule {
        self.fill_rule
    }
}

fn band_count(curves: usize) -> usize {
    (curves / CURVES_PER_BAND).clamp(1, MAX_BANDS)
}

fn bounds_of(curves: &[[[f32; 2]; 3]]) -> Option<Rect> {
    let mut points = curves.iter().flatten();
    let first = points.next()?;
    let (mut min, mut max) = (*first, *first);
    for point in points {
        for axis in 0..2 {
            min[axis] = min[axis].min(point[axis]);
            max[axis] = max[axis].max(point[axis]);
        }
    }
    let bounds = Rect::new(min[0], min[1], max[0] - min[0], max[1] - min[1]);
    let finite = min.iter().chain(&max).all(|value| value.is_finite());
    (finite && !bounds.is_empty()).then_some(bounds)
}

/// Sorts curves into `count` strips along `axis` (0 for vertical bands, 1 for horizontal ones).
fn build_bands(
    curves: &[[[f32; 2]; 3]],
    axis: usize,
    (start, length): (f32, f32),
    count: usize,
    overlap: f32,
    indices: &mut Vec<u32>,
) -> Vec<Band> {
    let across = 1 - axis;
    let extent = |curve: &[[f32; 2]; 3], axis: usize| {
        let values = curve.map(|point| point[axis]);
        (
            values[0].min(values[1]).min(values[2]),
            values[0].max(values[1]).max(values[2]),
        )
    };
    // The shader stops at the first curve that lies completely before the pixel, so the farthest come first.
    let mut order: Vec<(u32, f32, f32, f32)> = curves
        .iter()
        .zip(0_u32..)
        .filter_map(|(curve, index)| {
            let (min, max) = extent(curve, axis);
            // A line parallel to the ray never changes the winding number.
            (max > min).then(|| (index, min, max, extent(curve, across).1))
        })
        .collect();
    order.sort_by(|a, b| b.3.total_cmp(&a.3));

    let size = length / count as f32;
    let mut bands = Vec::with_capacity(count);
    let mut previous: Option<Band> = None;
    for band in 0..count {
        let low = start + size * band as f32 - overlap;
        let high = start + size * (band + 1) as f32 + overlap;
        let first = indices.len();
        indices.extend(
            order
                .iter()
                .filter(|(_, min, max, _)| *min <= high && *max >= low)
                .map(|(index, ..)| *index),
        );
        let len = indices.len() - first;
        // Neighbouring bands often hold the same curves; sharing them saves memory and cache misses.
        let same = previous.filter(|band| {
            let start = band.start as usize;
            band.len as usize == len && indices[start..start + len] == indices[first..]
        });
        let current = if let Some(shared) = same {
            indices.truncate(first);
            shared
        } else {
            Band {
                start: u32::try_from(first).unwrap_or(u32::MAX),
                len: u32::try_from(len).unwrap_or(0),
            }
        };
        bands.push(current);
        previous = Some(current);
    }
    bands
}

fn flatten_to_quads(path: &BezPath) -> Vec<[[f32; 2]; 3]> {
    let mut curves = Vec::new();
    let mut start = CurvePoint::ZERO;
    let mut current = CurvePoint::ZERO;
    let bounds = path.control_box();
    let tolerance = (bounds.width().max(bounds.height()) * CUBIC_TOLERANCE).max(1e-6);
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(point) => {
                push_line(&mut curves, current, start);
                start = point;
                current = point;
            }
            PathEl::LineTo(point) => {
                push_line(&mut curves, current, point);
                current = point;
            }
            PathEl::QuadTo(control, point) => {
                push_quad(&mut curves, current, control, point);
                current = point;
            }
            PathEl::CurveTo(a, b, point) => {
                push_cubic(&mut curves, CubicBez::new(current, a, b, point), tolerance);
                current = point;
            }
            PathEl::ClosePath => {
                push_line(&mut curves, current, start);
                current = start;
            }
        }
    }
    push_line(&mut curves, current, start);
    curves
}

#[expect(clippy::cast_possible_truncation, reason = "f32 precision is enough for outlines")]
fn to_array(point: CurvePoint) -> [f32; 2] {
    [point.x as f32, point.y as f32]
}

fn push_line(curves: &mut Vec<[[f32; 2]; 3]>, from: CurvePoint, to: CurvePoint) {
    // Points that are equal after rounding make a curve that covers nothing.
    let (from, to) = (to_array(from), to_array(to));
    if from.map(f32::to_bits) != to.map(f32::to_bits) {
        curves.push([from, to, to]);
    }
}

fn push_quad(curves: &mut Vec<[[f32; 2]; 3]>, from: CurvePoint, control: CurvePoint, to: CurvePoint) {
    curves.push([to_array(from), to_array(control), to_array(to)]);
}

fn push_cubic(curves: &mut Vec<[[f32; 2]; 3]>, cubic: CubicBez, tolerance: f64) {
    // The error of the best quadratic falls with the cube of the number of pieces.
    let error = (cubic.p3 - cubic.p2.to_vec2() * 3.0 + cubic.p1.to_vec2() * 3.0 - cubic.p0.to_vec2())
        .to_vec2()
        .hypot()
        * (3.0_f64.sqrt() / 36.0);
    let mut pieces = 1_u32;
    while pieces < 32 && error / f64::from(pieces).powi(3) > tolerance {
        pieces += 1;
    }
    for piece in 0..pieces {
        let range = f64::from(piece) / f64::from(pieces)..f64::from(piece + 1) / f64::from(pieces);
        let part = cubic.subsegment(range);
        let control = ((part.p1.to_vec2() + part.p2.to_vec2()) * 3.0 - part.p0.to_vec2() - part.p3.to_vec2()) / 4.0;
        push_quad(curves, part.p0, control.to_point(), part.p3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f64) -> BezPath {
        BezPath::from_svg(&format!("M0 0H{size}V{size}H0Z")).unwrap()
    }

    #[test]
    fn a_square_has_four_lines_and_skips_parallel_ones_in_bands() {
        let outline = Outline::from_path(&square(10.0), FillRule::NonZero).unwrap();
        assert_eq!(outline.curves().len(), 4);
        assert_eq!(outline.bounds(), Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(outline.horizontal_bands()[0].len, 2);
        assert_eq!(outline.vertical_bands()[0].len, 2);
    }

    #[test]
    fn open_contours_are_closed() {
        let path = BezPath::from_svg("M0 0H10V10").unwrap();
        let outline = Outline::from_path(&path, FillRule::NonZero).unwrap();
        assert_eq!(outline.curves().len(), 3);
    }

    #[test]
    fn empty_and_degenerate_paths_have_no_outline() {
        assert!(Outline::from_path(&BezPath::new(), FillRule::NonZero).is_none());
        assert!(Outline::from_svg("M0 0H10").is_none());
    }

    #[test]
    fn curves_in_a_band_are_sorted_by_their_far_edge() {
        let outline = Outline::from_svg("M0 0C40 0 60 80 100 100C30 90 10 40 0 0Z").unwrap();
        for band in outline.horizontal_bands() {
            let entries = &outline.indices()[band.start as usize..(band.start + band.len) as usize];
            let far: Vec<f32> = entries
                .iter()
                .map(|index| {
                    let curve = outline.curves()[*index as usize];
                    curve[0][0].max(curve[1][0]).max(curve[2][0])
                })
                .collect();
            assert!(far.is_sorted_by(|a, b| a >= b), "{far:?}");
        }
    }
}
