//! The one tooltip of the window. It waits before it opens, then follows the mouse from element to element.

use std::rc::Rc;

use web_time::{Duration, Instant};
use wui_scene::{Point, Recording, Rect, Transform};

use crate::app::App;
use crate::element::GlobalId;
use crate::motion::{self, Motion};
use crate::overlay::{Placement, place};

/// How long the mouse has to rest on an element before the first tooltip.
const DELAY: Duration = Duration::from_millis(500);
/// How long the tooltip stays while the mouse is between two elements.
const LINGER: Duration = Duration::from_millis(150);
/// How long after a tooltip the next one opens without a delay.
const WARM: Duration = Duration::from_millis(400);
/// Time to get from one element to the next.
const GLIDE: Duration = Duration::from_millis(180);
/// Part of the way after which the old content is gone and the new one appears.
const SWAP: f32 = 0.35;
/// Distance from the element.
const GAP: f32 = 6.0;

/// The tooltip, or the wait for it.
#[derive(Debug, Default)]
pub(crate) struct Tooltip {
    /// The element under the mouse, and since when.
    resting: Option<(GlobalId, Instant)>,
    shown: Option<Shown>,
    closed: Option<Instant>,
}

#[derive(Debug)]
struct Shown {
    owner: GlobalId,
    /// Where the bubble is now, and where it was when it had to move.
    bounds: Rect,
    start: Rect,
    moved: Option<Instant>,
    /// The bubble and what is in it, as painted last.
    bubble: Recording,
    content: Recording,
    /// What was in the bubble before it moved.
    previous: Option<Previous>,
    /// Since when the mouse is on nothing that has a tooltip.
    alone: Option<Instant>,
}

#[derive(Debug)]
struct Previous {
    content: Recording,
    origin: Point,
    opacity: f32,
}

impl Shown {
    /// How much of the way to the current element is done.
    fn arrival(&self, now: Instant) -> f32 {
        self.moved.map_or(1.0, |moved| motion::progress(moved, GLIDE, now))
    }

    /// Opacity of the new content on the way.
    fn content_opacity(&self, now: Instant) -> f32 {
        // Not before the old one is gone, or the two would be an unreadable mix.
        ((self.arrival(now) - SWAP) / SWAP).clamp(0.0, 1.0)
    }
}

impl Tooltip {
    /// Closes the tooltip and starts waiting anew.
    pub(crate) fn dismiss(&mut self) {
        *self = Self::default();
    }
}

impl App {
    pub(crate) fn paint_tooltip(&mut self) {
        let now = self.now();
        let mut tooltip = std::mem::take(&mut self.window.tooltip);
        if let Some(owner) = self.tooltip_owner() {
            if tooltip.shown.is_none() && self.is_tooltip_due(&mut tooltip, owner, now) {
                tooltip.shown = Some(Shown {
                    owner,
                    bounds: Rect::default(),
                    start: Rect::default(),
                    moved: None,
                    bubble: Recording::default(),
                    content: Recording::default(),
                    previous: None,
                    alone: None,
                });
            }
            if let Some(shown) = &mut tooltip.shown {
                shown.alone = None;
                self.follow(shown, owner, now);
            }
        } else {
            tooltip.resting = None;
            if let Some(shown) = &mut tooltip.shown {
                let alone = *shown.alone.get_or_insert_with(|| {
                    self.after(LINGER, Self::refresh).detach();
                    now
                });
                if now.duration_since(alone) >= LINGER {
                    tooltip.shown = None;
                    tooltip.closed = Some(now);
                }
            }
        }
        if let Some(shown) = &mut tooltip.shown {
            self.paint_bubble(shown, now);
        }
        self.window.tooltip = tooltip;
    }

    /// The topmost element under the mouse that has a tooltip.
    fn tooltip_owner(&self) -> Option<GlobalId> {
        let window = &self.window;
        let has_tooltip = |id: &GlobalId| {
            let listeners = window.next.listeners.get(id);
            listeners.is_some_and(|listeners| listeners.tooltip.is_some()) && window.next.hitbox(*id).is_some()
        };
        let mut hovered = window.hovered.iter().copied();
        hovered.find(has_tooltip).filter(|_| window.pressed.is_empty())
    }

    fn is_tooltip_due(&mut self, tooltip: &mut Tooltip, owner: GlobalId, now: Instant) -> bool {
        if tooltip.closed.is_some_and(|closed| now.duration_since(closed) < WARM) {
            return true;
        }
        match tooltip.resting {
            Some((known, since)) if known == owner => now.duration_since(since) >= DELAY,
            _ => {
                tooltip.resting = Some((owner, now));
                self.after(DELAY, Self::refresh).detach();
                false
            }
        }
    }

    /// Builds the content for an element and puts the bubble next to it, or on the way there.
    fn follow(&mut self, shown: &mut Shown, owner: GlobalId, now: Instant) {
        let build = self.window.next.listeners.get(&owner);
        let build = build.and_then(|listeners| listeners.tooltip.as_ref().map(Rc::clone));
        let anchor = self.window.next.hitbox(owner).map(|hitbox| hitbox.visible);
        let (Some(build), Some(anchor)) = (build, anchor) else {
            return;
        };
        if shown.owner != owner {
            shown.previous = Some(Previous {
                opacity: shown.content_opacity(now),
                content: std::mem::take(&mut shown.content),
                origin: shown.bounds.origin(),
            });
            shown.start = shown.bounds;
            shown.owner = owner;
            shown.moved = Some(now);
        }

        let mut element = build(self);
        self.window.current_id = tooltip_id();
        let size = self.fit_overlay(&mut element, 0.0);
        let origin = place(Placement::Below, anchor, size, self.window.size, GAP);
        let target = crate::layout::snap(Rect::from_origin(origin, size), self.window.scale);
        let arrival = shown.arrival(now);
        shown.bounds = if arrival < 1.0 && !self.window.reduced_motion {
            motion::mix_rect(shown.start, target, motion::ease_out(arrival))
        } else {
            target
        };
        // The mouse passes through, so that the tooltip never hides from itself.
        let hitboxes = self.window.next.hitboxes.len();
        element.prepaint_within(shown.bounds, self);
        self.window.next.hitboxes.truncate(hitboxes);

        let start = self.window.scene.position();
        self.window.first_box = None;
        element.paint(self);
        let inside = self.window.first_box.take().unwrap_or(start);
        shown.content = self.window.scene.take(inside);
        shown.bubble = self.window.scene.take(start);
        self.window.current_id = GlobalId::default();
    }

    fn paint_bubble(&mut self, shown: &mut Shown, now: Instant) {
        let arrival = shown.arrival(now);
        if arrival < 1.0 {
            self.refresh();
        } else {
            shown.previous = None;
        }
        let bounds = shown.bounds;
        // It grows out of the edge next to the element, which is above it nearly always.
        let pivot = Point::new(bounds.center().x, bounds.y);
        self.paint_present(tooltip_id(), Motion::pop(), pivot, |cx| {
            let scene = &mut cx.window.scene;
            scene.replay(&shown.bubble, &Transform::IDENTITY, 1.0);
            scene.push_clip(bounds, 0.0);
            if let Some(previous) = &shown.previous {
                let origin = previous.origin;
                let moved = Transform::translation(Point::new(bounds.x - origin.x, bounds.y - origin.y));
                let opacity = previous.opacity * (1.0 - arrival / SWAP);
                scene.replay(&previous.content, &moved, opacity);
            }
            scene.replay(&shown.content, &Transform::IDENTITY, shown.content_opacity(now));
            scene.pop_clip();
        });
    }
}

fn tooltip_id() -> GlobalId {
    GlobalId::default().child(&"tooltip")
}
