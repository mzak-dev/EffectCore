use std::fmt;
use std::rc::Rc;

use wui_scene::{Color, Point, Rect, Size};

use crate::app::App;
use crate::element::{AnyElement, GlobalId, IntoElement};
use crate::frame::{ActionListener, OverlayRecord};
use crate::motion::Motion;
use crate::style::ResolvedText;

/// Distance overlays keep from the edges of the window.
const MARGIN: f32 = 8.0;

/// Where an overlay goes relative to the element it belongs to.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Placement {
    /// Below, aligned with the left edge; above when there is no room.
    #[default]
    BelowStart,
    /// Below, aligned with the right edge; above when there is no room.
    BelowEnd,
    /// Below and centered; above when there is no room.
    Below,
    /// Above and centered; below when there is no room.
    Above,
    /// Above, aligned with the left edge; below when there is no room.
    AboveStart,
    /// To the right, aligned with the top; to the left when there is no room.
    Right,
    /// With the top-left corner at a point of the window.
    At(Point),
    /// In the middle of the window.
    Center,
    /// Centered horizontally at a distance from the top of the window.
    Top(f32),
}

/// Content shown above everything else, such as a menu, popover or dialog.
pub struct Overlay {
    content: AnyElement,
    placement: Placement,
    gap: f32,
    modal: bool,
    match_width: bool,
    backdrop: Option<Color>,
    motion: Motion,
    on_dismiss: Option<ActionListener>,
}

impl fmt::Debug for Overlay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Overlay")
            .field("placement", &self.placement)
            .field("modal", &self.modal)
            .finish_non_exhaustive()
    }
}

impl Overlay {
    /// Creates an overlay below its element.
    pub fn new(content: impl IntoElement) -> Self {
        Self {
            content: content.into_element(),
            placement: Placement::default(),
            gap: 4.0,
            modal: false,
            match_width: false,
            backdrop: None,
            motion: Motion::pop(),
            on_dismiss: None,
        }
    }

    /// Changes the position.
    #[must_use]
    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// Distance from the element.
    #[must_use]
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    /// Keeps keyboard focus inside while the overlay is open.
    #[must_use]
    pub fn modal(mut self) -> Self {
        self.modal = true;
        self
    }

    /// Covers the window behind the overlay with a color, usually a translucent one.
    #[must_use]
    pub fn backdrop(mut self, color: Color) -> Self {
        self.backdrop = Some(color);
        self
    }

    /// Changes how the overlay appears and disappears.
    #[must_use]
    pub fn motion(mut self, motion: Motion) -> Self {
        self.motion = motion;
        self
    }

    /// Makes the overlay at least as wide as its element.
    #[must_use]
    pub fn match_width(mut self) -> Self {
        self.match_width = true;
        self
    }

    /// Called on Escape and on clicks outside; it should stop rendering the overlay.
    #[must_use]
    pub fn on_dismiss(mut self, listener: impl Fn(&mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(listener));
        self
    }
}

/// An overlay waiting until the rest of the frame is done.
pub(crate) struct Deferred {
    overlay: Overlay,
    anchor: Rect,
    owner: GlobalId,
    text: ResolvedText,
    color: Color,
    pub(crate) key_parent: Option<usize>,
    bounds: Rect,
}

impl App {
    /// Queues an overlay of the current element; returns its position in the queue.
    pub(crate) fn defer_overlay(&mut self, overlay: Overlay, anchor: Rect) -> usize {
        self.window.deferred.push(Some(Deferred {
            overlay,
            anchor,
            owner: self.window.current_id,
            text: self.window.text.clone(),
            color: self.window.color,
            key_parent: None,
            bounds: Rect::default(),
        }));
        self.window.deferred.len() - 1
    }

    /// Lays out queued overlays, including the ones that queue further overlays.
    pub(crate) fn prepaint_overlays(&mut self) {
        let mut index = 0;
        while index < self.window.deferred.len() {
            if let Some(mut deferred) = self.window.deferred[index].take() {
                let window = self.window.size;
                let text = std::mem::replace(&mut self.window.text, deferred.text.clone());
                self.window.current_id = deferred.owner.child(&"overlay");
                let overlay = &mut deferred.overlay;
                let min_width = if overlay.match_width {
                    deferred.anchor.width
                } else {
                    0.0
                };
                let size = self.fit_overlay(&mut overlay.content, min_width);
                let origin = place(overlay.placement, deferred.anchor, size, window, overlay.gap);
                let bounds = crate::layout::snap(Rect::from_origin(origin, size), self.window.scale);
                deferred.bounds = bounds;
                let clips = std::mem::take(&mut self.window.clips);
                overlay.content.prepaint_within(bounds, self);
                self.window.clips = clips;
                self.window.text = text;
                self.window.next.overlays.push(OverlayRecord {
                    bounds,
                    on_dismiss: overlay.on_dismiss.clone(),
                    modal: overlay.modal,
                    layer: index + 1,
                });
                self.window.deferred[index] = Some(deferred);
            }
            index += 1;
        }
        self.window.current_id = GlobalId::default();
    }

    /// Lays out something that floats, no larger than the window; returns its size.
    pub(crate) fn fit_overlay(&mut self, content: &mut AnyElement, min_width: f32) -> Size {
        let max_width = self.window.size.width - 2.0 * MARGIN;
        let max_height = self.window.size.height - 2.0 * MARGIN;
        let mut size = content.layout_as_root(0, None, None, self);
        let wanted = size.width.max(min_width);
        if wanted > max_width || size.height > max_height || wanted > size.width {
            size = content.layout_as_root(0, Some(wanted.min(max_width)), Some(max_height), self);
            size.width = size.width.max(wanted.min(max_width));
        }
        size
    }

    pub(crate) fn paint_overlays(&mut self) {
        for (index, deferred) in std::mem::take(&mut self.window.deferred).into_iter().enumerate() {
            let Some(deferred) = deferred else { continue };
            self.window.layer = index + 1;
            self.window.key_node = deferred.key_parent;
            self.window.text = deferred.text;
            self.window.color = deferred.color;
            self.window.current_id = deferred.owner.child(&"overlay");
            self.window.scene.push_unclipped();
            let id = self.window.current_id;
            let mut overlay = deferred.overlay;
            if let Some(color) = overlay.backdrop {
                let window = Rect::from_origin(Point::default(), self.window.size);
                let motion = if overlay.motion == Motion::NONE {
                    Motion::NONE
                } else {
                    Motion::fade()
                };
                self.paint_present(id.child(&"backdrop"), motion, window.center(), |cx| {
                    cx.window.scene.fill(window, color, 0.0);
                });
            }
            let pivot = pivot(overlay.placement, deferred.anchor, deferred.bounds);
            self.paint_present(id, overlay.motion, pivot, |cx| overlay.content.paint(cx));
            self.window.scene.pop_clip();
        }
        self.window.layer = 0;
        self.window.key_node = None;
        self.window.current_id = GlobalId::default();
    }
}

/// The point an overlay grows out of: the closest one to its element, or its middle when it stands on its own.
fn pivot(placement: Placement, anchor: Rect, bounds: Rect) -> Point {
    let from = match placement {
        Placement::Center | Placement::Top(_) => bounds.center(),
        Placement::At(point) => point,
        _ => anchor.center(),
    };
    Point::new(
        from.x.min(bounds.right()).max(bounds.x),
        from.y.min(bounds.bottom()).max(bounds.y),
    )
}

pub(crate) fn place(placement: Placement, anchor: Rect, size: Size, window: Size, gap: f32) -> Point {
    let below = anchor.bottom() + gap;
    let above = anchor.y - gap - size.height;
    let fits_below = below + size.height + MARGIN <= window.height;
    let fits_above = above >= MARGIN;
    let down = if fits_below || !fits_above { below } else { above };
    let up = if fits_above || !fits_below { above } else { below };
    let middle = anchor.center().x - size.width * 0.5;
    let origin = match placement {
        Placement::BelowStart => Point::new(anchor.x, down),
        Placement::BelowEnd => Point::new(anchor.right() - size.width, down),
        Placement::Below => Point::new(middle, down),
        Placement::Above => Point::new(middle, up),
        Placement::AboveStart => Point::new(anchor.x, up),
        Placement::Right => {
            let right = anchor.right() + gap;
            let left = anchor.x - gap - size.width;
            let x = if right + size.width + MARGIN <= window.width || left < MARGIN {
                right
            } else {
                left
            };
            Point::new(x, anchor.y)
        }
        Placement::At(point) => point,
        Placement::Center => Point::new((window.width - size.width) * 0.5, (window.height - size.height) * 0.5),
        Placement::Top(distance) => Point::new((window.width - size.width) * 0.5, distance),
    };
    let limit = |value: f32, size: f32, window: f32| {
        value
            .min(window - size - MARGIN)
            .max(MARGIN.min(window - size).max(0.0))
    };
    Point::new(
        limit(origin.x, size.width, window.width),
        limit(origin.y, size.height, window.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size = Size::new(400.0, 300.0);

    #[test]
    fn overlays_flip_and_stay_inside() {
        let size = Size::new(100.0, 80.0);
        let top = Rect::new(50.0, 20.0, 60.0, 20.0);
        assert_eq!(
            place(Placement::BelowStart, top, size, WINDOW, 4.0),
            Point::new(50.0, 44.0)
        );
        let bottom = Rect::new(350.0, 260.0, 40.0, 20.0);
        assert_eq!(
            place(Placement::BelowStart, bottom, size, WINDOW, 4.0),
            Point::new(292.0, 176.0)
        );
        assert_eq!(
            place(Placement::Right, bottom, size, WINDOW, 4.0),
            Point::new(246.0, 212.0)
        );
        assert_eq!(
            place(Placement::Center, bottom, size, WINDOW, 4.0),
            Point::new(150.0, 110.0)
        );
        // An overlay covering the whole window is not pushed out of it.
        assert_eq!(
            place(Placement::Center, bottom, WINDOW, WINDOW, 4.0),
            Point::new(0.0, 0.0)
        );
    }
}
