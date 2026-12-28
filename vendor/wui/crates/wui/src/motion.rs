//! Movement: values on their way to a target, and elements that come and go.

use web_time::{Duration, Instant};
use wui_scene::{Point, Recording, Rect, Transform};

use crate::app::App;
use crate::element::GlobalId;

/// How an element appears and disappears. The picture of it stays for the way out, after the element itself is gone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    scale: f32,
    offset: Point,
    enter: Duration,
    leave: Duration,
}

impl Motion {
    /// Appears and disappears at once.
    pub const NONE: Self = Self {
        scale: 1.0,
        offset: Point::new(0.0, 0.0),
        enter: Duration::ZERO,
        leave: Duration::ZERO,
    };

    /// Only changes the opacity.
    pub const fn fade() -> Self {
        Self {
            enter: Duration::from_millis(120),
            leave: Duration::from_millis(90),
            ..Self::NONE
        }
    }

    /// Grows a little out of the element it belongs to, for menus and other small things.
    pub const fn pop() -> Self {
        Self {
            scale: 0.95,
            ..Self::fade()
        }
    }

    /// Comes from a distance, and leaves in that direction.
    pub const fn slide(offset: Point) -> Self {
        Self {
            offset,
            enter: Duration::from_millis(200),
            leave: Duration::from_millis(140),
            ..Self::NONE
        }
    }

    /// Where the element is when `amount` of it is there.
    fn transform(&self, amount: f32, pivot: Point) -> Transform {
        Transform {
            scale: 1.0 - (1.0 - self.scale) * (1.0 - amount),
            pivot,
            offset: Point::new(self.offset.x * (1.0 - amount), self.offset.y * (1.0 - amount)),
        }
    }
}

/// Fast at first and slow at the end, so that a reaction is visible at once.
pub(crate) fn ease_out(progress: f32) -> f32 {
    1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3)
}

/// Share of `duration` that has passed.
pub(crate) fn progress(started: Instant, duration: Duration, now: Instant) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    (now.duration_since(started).as_secs_f32() / duration.as_secs_f32()).min(1.0)
}

pub(crate) fn mix(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

pub(crate) fn mix_rect(from: Rect, to: Rect, amount: f32) -> Rect {
    Rect::new(
        mix(from.x, to.x, amount),
        mix(from.y, to.y, amount),
        mix(from.width, to.width, amount),
        mix(from.height, to.height, amount),
    )
}

/// A number that moves to its target instead of jumping there.
#[derive(Debug, Clone, Copy, Default)]
struct Moving {
    from: f32,
    to: f32,
    started: Option<Instant>,
    is_known: bool,
}

/// An element that is on screen.
#[derive(Debug)]
struct Present {
    id: GlobalId,
    motion: Motion,
    pivot: Point,
    picture: Recording,
    entered: Instant,
    frame: u64,
}

/// The picture of an element that is gone.
#[derive(Debug)]
struct Leaving {
    id: GlobalId,
    motion: Motion,
    pivot: Point,
    picture: Recording,
    left: Instant,
    /// How much of it was there when it had to go.
    amount: f32,
}

/// Elements on screen that will leave a picture behind, and the pictures that are still visible.
#[derive(Debug, Default)]
pub(crate) struct Presence {
    present: Vec<Present>,
    leaving: Vec<Leaving>,
}

impl App {
    /// A number of an element on its way to `target`; the first one is taken as it is.
    pub(crate) fn moving(&mut self, id: GlobalId, target: f32, duration: Duration) -> f32 {
        let now = self.now();
        let is_calm = self.window.reduced_motion;
        let moving = self.window.state::<Moving>(id);
        let passed = moving.started.map_or(1.0, |started| progress(started, duration, now));
        let current = mix(moving.from, moving.to, ease_out(passed));
        let is_new_target = (moving.to - target).abs() > f32::EPSILON;
        if is_calm || !moving.is_known {
            *moving = Moving {
                from: target,
                to: target,
                started: None,
                is_known: true,
            };
            return target;
        }
        if is_new_target {
            moving.from = current;
            moving.to = target;
            moving.started = Some(now);
        }
        if is_new_target || passed < 1.0 {
            self.refresh();
        }
        current
    }

    /// Paints something that appears with a movement and leaves its picture behind for a moment.
    ///
    /// Must not be used inside of itself, or the inner picture would be left twice.
    pub(crate) fn paint_present(&mut self, id: GlobalId, motion: Motion, pivot: Point, paint: impl FnOnce(&mut Self)) {
        if motion == Motion::NONE {
            paint(self);
            return;
        }
        let now = self.now();
        let frame = self.window.frame_number;
        let from = self.window.scene.position();
        paint(self);
        let known = self.window.presence.present.iter().position(|item| item.id == id);
        let index = known.unwrap_or_else(|| {
            self.window.presence.leaving.retain(|item| item.id != id);
            self.window.presence.present.push(Present {
                id,
                motion,
                pivot,
                picture: Recording::default(),
                entered: now,
                frame,
            });
            self.window.presence.present.len() - 1
        });
        let entered = self.window.presence.present[index].entered;
        let passed = progress(entered, motion.enter, now);
        let picture = if passed < 1.0 {
            let picture = self.window.scene.take(from);
            let amount = ease_out(passed);
            let transform = self.movement(&motion, amount, pivot);
            self.window.scene.replay(&picture, &transform, amount);
            self.refresh();
            picture
        } else {
            self.window.scene.record(from)
        };
        let item = &mut self.window.presence.present[index];
        item.picture = picture;
        item.pivot = pivot;
        item.motion = motion;
        item.frame = frame;
    }

    /// Paints the pictures of elements that were there in the last frame and now are not.
    pub(crate) fn paint_leaving(&mut self) {
        let now = self.now();
        let frame = self.window.frame_number;
        let mut presence = std::mem::take(&mut self.window.presence);
        let gone = presence.present.extract_if(.., |item| item.frame != frame);
        let gone = gone.filter(|item| !item.picture.is_empty());
        presence.leaving.extend(gone.map(|item| Leaving {
            amount: ease_out(progress(item.entered, item.motion.enter, now)),
            id: item.id,
            motion: item.motion,
            pivot: item.pivot,
            picture: item.picture,
            left: now,
        }));
        presence
            .leaving
            .retain(|item| progress(item.left, item.motion.leave, now) < 1.0);
        for item in &presence.leaving {
            let left = progress(item.left, item.motion.leave, now);
            let amount = item.amount * (1.0 - left);
            let transform = self.movement(&item.motion, amount, item.pivot);
            self.window.scene.replay(&item.picture, &transform, amount);
        }
        if !presence.leaving.is_empty() {
            self.refresh();
        }
        self.window.presence = presence;
    }

    fn movement(&self, motion: &Motion, amount: f32, pivot: Point) -> Transform {
        if self.window.reduced_motion {
            Transform::IDENTITY
        } else {
            motion.transform(amount, pivot)
        }
    }
}
