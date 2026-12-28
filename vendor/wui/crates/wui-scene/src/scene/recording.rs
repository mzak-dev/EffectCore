use super::{Clip, ClipId, Primitive, Scene};
use crate::{Corners, Point, Rect};

/// A change of size around a fixed point, followed by a move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// Factor for sizes.
    pub scale: f32,
    /// The point that scaling leaves in place.
    pub pivot: Point,
    /// Movement.
    pub offset: Point,
}

impl Transform {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        scale: 1.0,
        pivot: Point::new(0.0, 0.0),
        offset: Point::new(0.0, 0.0),
    };

    /// Only moves.
    pub const fn translation(offset: Point) -> Self {
        Self {
            offset,
            ..Self::IDENTITY
        }
    }

    /// Whether nothing changes.
    pub fn is_identity(&self) -> bool {
        (self.scale - 1.0).abs() < 1e-4 && self.offset.x.abs() < 1e-3 && self.offset.y.abs() < 1e-3
    }

    fn point(&self, point: Point) -> Point {
        Point::new(
            self.pivot.x + (point.x - self.pivot.x) * self.scale + self.offset.x,
            self.pivot.y + (point.y - self.pivot.y) * self.scale + self.offset.y,
        )
    }

    fn rect(&self, rect: Rect) -> Rect {
        let origin = self.point(rect.origin());
        Rect::new(origin.x, origin.y, rect.width * self.scale, rect.height * self.scale)
    }

    fn primitive(&self, primitive: &mut Primitive) {
        let scale = self.scale;
        match primitive {
            Primitive::Quad(quad) => {
                quad.rect = self.rect(quad.rect);
                let (border, radii) = (&mut quad.border, &mut quad.radii);
                for length in [
                    &mut border.top,
                    &mut border.right,
                    &mut border.bottom,
                    &mut border.left,
                    &mut radii.top_left,
                    &mut radii.top_right,
                    &mut radii.bottom_right,
                    &mut radii.bottom_left,
                ] {
                    *length *= scale;
                }
            }
            Primitive::Gradient(gradient) => {
                gradient.rect = self.rect(gradient.rect);
                let radii = &mut gradient.radii;
                for radius in [
                    &mut radii.top_left,
                    &mut radii.top_right,
                    &mut radii.bottom_right,
                    &mut radii.bottom_left,
                ] {
                    *radius *= scale;
                }
            }
            Primitive::Shadow(shadow) => {
                shadow.rect = self.rect(shadow.rect);
                shadow.radius *= scale;
                shadow.blur *= scale;
            }
            Primitive::Shape(shape) => {
                shape.origin = self.point(shape.origin);
                shape.scale *= scale;
            }
            Primitive::Image(image) => {
                image.rect = self.rect(image.rect);
                image.radius *= scale;
            }
            Primitive::DotGrid(grid) => {
                grid.rect = self.rect(grid.rect);
                grid.origin = self.point(grid.origin);
                grid.spacing *= scale;
                grid.radius *= scale;
            }
        }
    }
}

fn scaled(radii: Corners, scale: f32) -> Corners {
    Corners {
        top_left: radii.top_left * scale,
        top_right: radii.top_right * scale,
        bottom_right: radii.bottom_right * scale,
        bottom_left: radii.bottom_left * scale,
    }
}

/// Part of a scene that can be painted again: elsewhere, smaller or fading, also after its source is gone.
#[derive(Debug, Clone, Default)]
pub struct Recording {
    /// Primitives with their clips; none for what was only limited by the edges of the scene.
    items: Vec<(Option<Clip>, Primitive)>,
}

impl Recording {
    /// Whether nothing was painted.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The same at another place or in another size.
    #[must_use]
    pub fn transformed(&self, transform: &Transform) -> Self {
        let items = self.items.iter().map(|(clip, primitive)| {
            let mut primitive = primitive.clone();
            transform.primitive(&mut primitive);
            let clip = clip.map(|clip| Clip {
                rect: transform.rect(clip.rect),
                radii: scaled(clip.radii, transform.scale),
            });
            (clip, primitive)
        });
        Self { items: items.collect() }
    }
}

impl Scene {
    /// Position in the paint list, for recording what is painted from here on.
    pub fn position(&self) -> usize {
        self.primitives.len()
    }

    /// Copies everything painted since a [`position`](Self::position).
    pub fn record(&self, from: usize) -> Recording {
        let painted = self.primitives.get(from..).unwrap_or_default();
        let items = painted
            .iter()
            .map(|(clip, primitive)| (self.recorded_clip(*clip), primitive.clone()))
            .collect();
        Recording { items }
    }

    /// Like [`record`](Self::record), but also removes it from the scene.
    pub fn take(&mut self, from: usize) -> Recording {
        let recording = self.record(from);
        self.primitives.truncate(from);
        recording
    }

    /// Paints a recording. The opacity it was painted with is part of it, so only `opacity` is applied.
    pub fn replay(&mut self, recording: &Recording, transform: &Transform, opacity: f32) {
        if opacity <= 0.0 || transform.scale <= 0.0 {
            return;
        }
        let around = std::mem::replace(&mut self.opacity, opacity.min(1.0));
        let surrounding = self.clip();
        let mut current: Option<Clip> = None;
        for (clip, primitive) in &recording.items {
            // What already limits painting here stays where it is.
            let clip = clip.filter(|clip| *clip != surrounding);
            if clip != current {
                if current.is_some() {
                    self.pop_clip();
                }
                if let Some(clip) = clip {
                    self.push_clip_with(transform.rect(clip.rect), scaled(clip.radii, transform.scale));
                }
                current = clip;
            }
            let mut primitive = primitive.clone();
            transform.primitive(&mut primitive);
            self.push(primitive);
        }
        if current.is_some() {
            self.pop_clip();
        }
        self.opacity = around;
    }

    fn recorded_clip(&self, id: ClipId) -> Option<Clip> {
        (id != ClipId(0)).then(|| self.clips[id.0 as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, ScaleFactor, Size};

    fn quad(scene: &Scene, index: usize) -> Option<(Rect, f32)> {
        match &scene.primitives()[index].1 {
            Primitive::Quad(quad) => Some((quad.rect, quad.background.a)),
            _ => None,
        }
    }

    #[test]
    fn recordings_can_be_moved_scaled_and_faded() {
        let mut scene = Scene::new(Size::new(200.0, 200.0), ScaleFactor(1.0), Color::BLACK);
        scene.fill(Rect::new(0.0, 0.0, 10.0, 10.0), Color::WHITE, 0.0);
        let from = scene.position();
        scene.push_clip(Rect::new(20.0, 20.0, 40.0, 40.0), 0.0);
        scene.fill(Rect::new(20.0, 20.0, 40.0, 40.0), Color::WHITE, 0.0);
        scene.pop_clip();
        let recording = scene.take(from);
        assert_eq!(scene.primitives().len(), 1);

        let transform = Transform {
            scale: 0.5,
            pivot: Point::new(40.0, 40.0),
            offset: Point::new(100.0, 0.0),
        };
        scene.replay(&recording, &transform, 0.5);
        assert_eq!(quad(&scene, 1), Some((Rect::new(130.0, 30.0, 20.0, 20.0), 0.5)));
        let clip = scene.clips()[scene.primitives()[1].0.0 as usize];
        assert_eq!(clip.rect, Rect::new(130.0, 30.0, 20.0, 20.0));
        // Nothing of it stays behind for what is painted next.
        assert_eq!(scene.clip().rect, Rect::new(0.0, 0.0, 200.0, 200.0));
        assert!((scene.opacity() - 1.0).abs() < f32::EPSILON);
        scene.replay(&recording, &transform, 0.0);
        assert_eq!(scene.primitives().len(), 2);
    }
}
