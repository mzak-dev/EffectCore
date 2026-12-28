mod recording;

use std::sync::Arc;

pub use recording::{Recording, Transform};

use crate::{Color, Corners, Edges, ImageData, Outline, Point, Rect, ScaleFactor, Size};

/// A filled rectangle with optional border and rounded corners.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Quad {
    /// Outer edge, including the border.
    pub rect: Rect,
    /// Fill.
    pub background: Color,
    /// Color of the border.
    pub border_color: Color,
    /// Width of the border on every side.
    pub border: Edges,
    /// Corner radii.
    pub radii: Corners,
}

/// A rounded rectangle whose color changes along a line. More than two colors are several of them with the ranges of
/// the parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gradient {
    /// Outer edge.
    pub rect: Rect,
    /// Corner radii.
    pub radii: Corners,
    /// Direction in degrees as in CSS: 0 is up, 90 to the right and 180 down.
    pub angle: f32,
    /// The part of the way, from 0 to 1, on which `colors` are used. Nothing is drawn outside of it.
    pub range: [f32; 2],
    /// Colors at both ends of the range.
    pub colors: [Color; 2],
}

/// A soft shadow of a rounded rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    /// The rectangle casting the shadow, already offset.
    pub rect: Rect,
    /// Corner radius of the rectangle.
    pub radius: f32,
    /// Blur radius as in CSS.
    pub blur: f32,
    /// Shadow color.
    pub color: Color,
}

/// A glyph, icon or drawing placed on screen.
#[derive(Debug, Clone)]
pub struct ShapeDraw {
    /// The curves to fill.
    pub outline: Arc<Outline>,
    /// Where the origin of the outline goes.
    pub origin: Point,
    /// Logical pixels per outline unit.
    pub scale: f32,
    /// Fill color.
    pub color: Color,
    /// Extra weight for small text in physical pixels, 0 for exact coverage.
    pub embolden: f32,
}

/// A picture placed on screen.
#[derive(Debug, Clone)]
pub struct ImageDraw {
    /// The pixels.
    pub image: Arc<ImageData>,
    /// Destination.
    pub rect: Rect,
    /// Corner radius.
    pub radius: f32,
    /// Multiplied into the alpha of every pixel.
    pub opacity: f32,
}

/// A regular grid of dots, the background of a board.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DotGrid {
    /// Area to cover.
    pub rect: Rect,
    /// Position of one of the dots.
    pub origin: Point,
    /// Distance between dots.
    pub spacing: f32,
    /// Radius of a dot.
    pub radius: f32,
    /// Dot color.
    pub color: Color,
}

/// One entry of a [`Scene`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Primitive {
    /// See [`Quad`].
    Quad(Quad),
    /// See [`Gradient`].
    Gradient(Gradient),
    /// See [`Shadow`].
    Shadow(Shadow),
    /// See [`ShapeDraw`].
    Shape(ShapeDraw),
    /// See [`ImageDraw`].
    Image(ImageDraw),
    /// See [`DotGrid`].
    DotGrid(DotGrid),
}

/// Area outside of which nothing is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip {
    /// Visible area.
    pub rect: Rect,
    /// Radii of the corners of the visible area.
    pub radii: Corners,
}

/// Position of a [`Clip`] in [`Scene::clips`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipId(pub u32);

/// Ordered paint list for one frame, in logical pixels.
#[derive(Debug, Clone)]
pub struct Scene {
    size: Size,
    scale: ScaleFactor,
    background: Color,
    primitives: Vec<(ClipId, Primitive)>,
    clips: Vec<Clip>,
    stack: Vec<ClipId>,
    opacity: f32,
}

/// The corners of what two areas have in common. A corner that belongs to one of them stays as round as it was there.
fn shared_corners(a: &Clip, b: &Clip) -> Corners {
    let shared = a.rect.intersection(&b.rect);
    let radius = |corner: fn(&Rect) -> Point, radius: fn(&Corners) -> f32| {
        let own = |clip: &Clip| {
            let is_same = corner(&clip.rect).distance(corner(&shared)) < 0.01;
            if is_same { radius(&clip.radii) } else { 0.0 }
        };
        own(a).max(own(b))
    };
    Corners {
        top_left: radius(Rect::origin, |radii| radii.top_left),
        top_right: radius(|rect| Point::new(rect.right(), rect.y), |radii| radii.top_right),
        bottom_right: radius(
            |rect| Point::new(rect.right(), rect.bottom()),
            |radii| radii.bottom_right,
        ),
        bottom_left: radius(|rect| Point::new(rect.x, rect.bottom()), |radii| radii.bottom_left),
    }
}

impl Scene {
    /// Creates an empty scene covering `size`.
    pub fn new(size: Size, scale: ScaleFactor, background: Color) -> Self {
        Self {
            size,
            scale,
            background,
            primitives: Vec::new(),
            clips: vec![Clip {
                rect: Rect::new(0.0, 0.0, size.width, size.height),
                radii: Corners::all(0.0),
            }],
            stack: vec![ClipId(0)],
            opacity: 1.0,
        }
    }

    /// Size of the target.
    pub fn size(&self) -> Size {
        self.size
    }

    /// Scale of the target.
    pub fn scale(&self) -> ScaleFactor {
        self.scale
    }

    /// Color the target is cleared to.
    pub fn background(&self) -> Color {
        self.background
    }

    /// Primitives in paint order with the clip that applies to each.
    pub fn primitives(&self) -> &[(ClipId, Primitive)] {
        &self.primitives
    }

    /// Every clip used by the primitives.
    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    /// The clip new primitives get.
    pub fn clip(&self) -> Clip {
        self.clips[self.clip_id().0 as usize]
    }

    fn clip_id(&self) -> ClipId {
        self.stack.last().copied().unwrap_or(ClipId(0))
    }

    /// Restricts painting to `rect` until the matching [`pop_clip`](Self::pop_clip).
    pub fn push_clip(&mut self, rect: Rect, radius: f32) {
        self.push_clip_with(rect, Corners::all(radius));
    }

    /// Like [`push_clip`](Self::push_clip), with a radius for each corner.
    pub fn push_clip_with(&mut self, rect: Rect, radii: Corners) {
        let current = self.clip();
        let clip = Clip {
            rect: current.rect.intersection(&rect),
            radii: shared_corners(&current, &Clip { rect, radii }),
        };
        let id = ClipId(u32::try_from(self.clips.len()).unwrap_or(0));
        self.clips.push(clip);
        self.stack.push(id);
    }

    /// Starts painting without the surrounding clips, for overlays; ends with [`pop_clip`](Self::pop_clip).
    pub fn push_unclipped(&mut self) {
        self.stack.push(ClipId(0));
    }

    /// Ends the latest [`push_clip`](Self::push_clip).
    pub fn pop_clip(&mut self) {
        debug_assert!(self.stack.len() > 1, "pop_clip without push_clip");
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    /// Opacity multiplied into everything pushed from now on.
    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    /// Changes the opacity of everything pushed from now on.
    pub fn set_opacity(&mut self, opacity: f32) {
        self.opacity = opacity.clamp(0.0, 1.0);
    }

    /// Appends a primitive unless it is completely invisible.
    pub fn push(&mut self, mut primitive: Primitive) {
        if self.opacity < 1.0 {
            fade(&mut primitive, self.opacity);
        }
        let bounds = match &primitive {
            Primitive::Quad(quad) => {
                if quad.background.a <= 0.0 && (quad.border_color.a <= 0.0 || quad.border == Edges::default()) {
                    return;
                }
                quad.rect
            }
            Primitive::Gradient(gradient) => gradient.rect,
            Primitive::Shadow(shadow) => shadow.rect.inflate(shadow.blur * 1.5),
            Primitive::Shape(shape) => {
                if shape.color.a <= 0.0 {
                    return;
                }
                let bounds = shape.outline.bounds();
                Rect::new(
                    shape.origin.x + bounds.x * shape.scale,
                    shape.origin.y + bounds.y * shape.scale,
                    bounds.width * shape.scale,
                    bounds.height * shape.scale,
                )
                .inflate(1.0)
            }
            Primitive::Image(image) => image.rect,
            Primitive::DotGrid(grid) => grid.rect,
        };
        if self.clip().rect.intersects(&bounds) {
            self.primitives.push((self.clip_id(), primitive));
        }
    }

    /// Appends a filled rectangle.
    pub fn fill(&mut self, rect: Rect, color: Color, radius: f32) {
        self.push(Primitive::Quad(Quad {
            rect,
            background: color,
            radii: Corners::all(radius),
            ..Quad::default()
        }));
    }

    /// Appends a filled outline.
    pub fn shape(&mut self, outline: &Arc<Outline>, origin: Point, scale: f32, color: Color) {
        self.push(Primitive::Shape(ShapeDraw {
            outline: Arc::clone(outline),
            origin,
            scale,
            color,
            embolden: 0.0,
        }));
    }
}

fn fade(primitive: &mut Primitive, opacity: f32) {
    match primitive {
        Primitive::Quad(quad) => {
            quad.background.a *= opacity;
            quad.border_color.a *= opacity;
        }
        Primitive::Gradient(gradient) => gradient.colors = gradient.colors.map(|color| color.opacity(opacity)),
        Primitive::Shadow(shadow) => shadow.color.a *= opacity,
        Primitive::Shape(shape) => shape.color.a *= opacity,
        Primitive::Image(image) => image.opacity *= opacity,
        Primitive::DotGrid(grid) => grid.color.a *= opacity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        Scene::new(Size::new(100.0, 100.0), ScaleFactor(1.0), Color::BLACK)
    }

    #[test]
    fn invisible_primitives_are_dropped() {
        let mut scene = scene();
        scene.fill(Rect::new(200.0, 0.0, 10.0, 10.0), Color::WHITE, 0.0);
        scene.fill(Rect::new(0.0, 0.0, 10.0, 10.0), Color::TRANSPARENT, 0.0);
        assert!(scene.primitives().is_empty());
        scene.fill(Rect::new(95.0, 0.0, 10.0, 10.0), Color::WHITE, 0.0);
        assert_eq!(scene.primitives().len(), 1);
    }

    #[test]
    fn nested_clips_intersect() {
        let mut scene = scene();
        scene.push_clip(Rect::new(10.0, 10.0, 50.0, 50.0), 4.0);
        scene.push_clip(Rect::new(40.0, 0.0, 50.0, 100.0), 0.0);
        assert_eq!(scene.clip().rect, Rect::new(40.0, 10.0, 20.0, 50.0));
        scene.pop_clip();
        // A clip that cuts nothing keeps the rounded corners of the one around it.
        scene.push_clip(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0);
        assert_eq!(scene.clip().radii, Corners::all(4.0));
    }

    #[test]
    fn corners_stay_round_when_only_the_other_side_is_cut() {
        let mut scene = scene();
        scene.push_clip(Rect::new(10.0, 10.0, 50.0, 50.0), 4.0);
        scene.push_clip(Rect::new(-20.0, 10.0, 50.0, 50.0), 0.0);
        assert_eq!(scene.clip().rect, Rect::new(10.0, 10.0, 20.0, 50.0));
        let left = Corners {
            top_left: 4.0,
            bottom_left: 4.0,
            ..Corners::default()
        };
        assert_eq!(scene.clip().radii, left);
    }
}
