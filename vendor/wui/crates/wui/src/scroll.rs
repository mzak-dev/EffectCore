use std::cell::Cell;
use std::rc::Rc;

use wui_scene::{Point, Rect, Size};

/// How far a scrollable element is scrolled. Keep one in a view to control scrolling from outside.
#[derive(Debug, Clone, Default)]
pub struct ScrollHandle(Rc<Cell<ScrollState>>);

#[derive(Debug, Clone, Copy, Default)]
struct ScrollState {
    offset: Point,
    viewport: Rect,
    content: Size,
    /// Rectangle in content coordinates that should become visible, and whether to center it.
    reveal: Option<(Rect, bool)>,
}

impl PartialEq for ScrollHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl ScrollHandle {
    /// Creates a handle at the start.
    pub fn new() -> Self {
        Self::default()
    }

    fn change(&self, change: impl FnOnce(&mut ScrollState)) {
        let mut state = self.0.get();
        change(&mut state);
        self.0.set(state);
    }

    /// Distance from the start of the content.
    pub fn offset(&self) -> Point {
        self.0.get().offset
    }

    /// The visible area in window coordinates, as of the last frame.
    pub fn viewport(&self) -> Rect {
        self.0.get().viewport
    }

    /// Size of the content, as of the last frame.
    pub fn content(&self) -> Size {
        self.0.get().content
    }

    /// The furthest possible offset.
    pub fn max_offset(&self) -> Point {
        let state = self.0.get();
        Point::new(
            (state.content.width - state.viewport.width).max(0.0),
            (state.content.height - state.viewport.height).max(0.0),
        )
    }

    /// Scrolls to an offset; it is limited to the content when the element is drawn.
    pub fn set_offset(&self, offset: Point) {
        self.change(|state| {
            state.offset = offset;
            state.reveal = None;
        });
    }

    /// Scrolls by a distance and returns whether anything moved.
    pub fn scroll_by(&self, delta: Point) -> bool {
        let max = self.max_offset();
        let old = self.offset();
        let new = Point::new((old.x + delta.x).clamp(0.0, max.x), (old.y + delta.y).clamp(0.0, max.y));
        self.set_offset(new);
        old.distance(new) > 0.01
    }

    /// Scrolls in the next frame just far enough to show a rectangle in content coordinates.
    pub fn reveal(&self, rect: Rect) {
        self.change(|state| state.reveal = Some((rect, false)));
    }

    /// Scrolls in the next frame so that a rectangle in content coordinates is in the middle.
    pub fn reveal_centered(&self, rect: Rect) {
        self.change(|state| state.reveal = Some((rect, true)));
    }

    /// Takes over the sizes of the current frame and returns the offset to use.
    pub fn update(&self, viewport: Rect, content: Size) -> Point {
        self.change(|state| {
            state.viewport = viewport;
            state.content = content;
            if let Some((rect, centered)) = state.reveal.take() {
                let along = |offset: f32, start: f32, size: f32, visible: f32| {
                    if centered {
                        start + size * 0.5 - visible * 0.5
                    } else if start < offset || size > visible {
                        start
                    } else if start + size > offset + visible {
                        start + size - visible
                    } else {
                        offset
                    }
                };
                state.offset = Point::new(
                    along(state.offset.x, rect.x, rect.width, viewport.width),
                    along(state.offset.y, rect.y, rect.height, viewport.height),
                );
            }
        });
        let max = self.max_offset();
        self.change(|state| {
            state.offset = Point::new(state.offset.x.clamp(0.0, max.x), state.offset.y.clamp(0.0, max.y));
        });
        self.offset()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveals_with_the_least_movement_and_stays_in_range() {
        let handle = ScrollHandle::new();
        let viewport = Rect::new(0.0, 0.0, 100.0, 100.0);
        handle.update(viewport, Size::new(100.0, 1000.0));
        handle.reveal(Rect::new(0.0, 150.0, 10.0, 20.0));
        assert_eq!(handle.update(viewport, Size::new(100.0, 1000.0)), Point::new(0.0, 70.0));
        handle.reveal(Rect::new(0.0, 100.0, 10.0, 20.0));
        assert_eq!(handle.update(viewport, Size::new(100.0, 1000.0)), Point::new(0.0, 70.0));
        assert_eq!(handle.update(viewport, Size::new(100.0, 120.0)), Point::new(0.0, 20.0));
    }
}
