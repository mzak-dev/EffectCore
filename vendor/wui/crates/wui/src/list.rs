use std::ops::Range;

use taffy::{NodeId, Overflow};
use wui_scene::{Rect, Size};

use crate::app::App;
use crate::element::{AnyElement, Element, ElementId, IntoElement};
use crate::frame::Hitbox;
use crate::scroll::ScrollHandle;

type BuildItems = Box<dyn FnOnce(Range<usize>, &mut App) -> Vec<AnyElement>>;

/// A scrolling list of rows with the same height that only builds the visible ones.
pub struct List {
    count: usize,
    row_height: f32,
    handle: ScrollHandle,
    build: Option<BuildItems>,
    rows: Vec<AnyElement>,
    /// Extra content width for lists that also scroll sideways.
    content_width: Option<f32>,
    /// Takes the height of its rows instead of filling the parent.
    fits_content: bool,
}

impl std::fmt::Debug for List {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("List")
            .field("count", &self.count)
            .field("row_height", &self.row_height)
            .finish_non_exhaustive()
    }
}

/// Creates a list of `count` rows; `build` returns the elements for a range of them.
pub fn list(
    count: usize,
    row_height: f32,
    handle: &ScrollHandle,
    build: impl FnOnce(Range<usize>, &mut App) -> Vec<AnyElement> + 'static,
) -> List {
    List {
        count,
        row_height,
        handle: handle.clone(),
        build: Some(Box::new(build)),
        rows: Vec::new(),
        content_width: None,
        fits_content: false,
    }
}

impl List {
    /// Makes rows wider than the list and lets it scroll sideways.
    #[must_use]
    pub fn content_width(mut self, width: f32) -> Self {
        self.content_width = Some(width);
        self
    }

    /// Takes only the height of the rows, up to the limit set by the parent.
    #[must_use]
    pub fn fit_content(mut self) -> Self {
        self.fits_content = true;
        self
    }
}

impl ScrollHandle {
    /// Scrolls a [`list`] in the next frame so that a row is visible.
    pub fn reveal_row(&self, row: usize, row_height: f32) {
        self.reveal(Rect::new(self.offset().x, row as f32 * row_height, 0.0, row_height));
    }
}

/// Rows of the given height between two offsets.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "offsets are positive and limited by the number of rows"
)]
fn visible_rows(offset: f32, height: f32, row_height: f32, count: usize) -> Range<usize> {
    let first = (offset / row_height).floor().max(0.0) as usize;
    let last = ((offset + height) / row_height).ceil().max(0.0) as usize;
    first.min(count)..last.min(count)
}

impl Element for List {
    fn key(&self) -> Option<ElementId> {
        None
    }

    fn layout(&mut self, cx: &mut App) -> NodeId {
        let height = self.count as f32 * self.row_height;
        let style = taffy::Style {
            size: taffy::Size {
                width: taffy::Dimension::percent(1.0),
                height: if self.fits_content {
                    taffy::Dimension::length(height)
                } else {
                    taffy::Dimension::percent(1.0)
                },
            },
            overflow: taffy::Point {
                x: Overflow::Hidden,
                y: Overflow::Scroll,
            },
            flex_grow: if self.fits_content { 0.0 } else { 1.0 },
            flex_shrink: 1.0,
            ..taffy::Style::default()
        };
        cx.window.layout.node(style, &[])
    }

    fn prepaint(&mut self, bounds: Rect, cx: &mut App) {
        let id = cx.window.current_id;
        let width = self.content_width.map_or(bounds.width, |width| width.max(bounds.width));
        let content = Size::new(width, self.count as f32 * self.row_height);
        let offset = self.handle.update(bounds, content);
        cx.window.next.hitboxes.push(Hitbox {
            id,
            bounds,
            visible: bounds.intersection(&cx.window.visible_area()),
            occlude: false,
            cursor: None,
            scroll: Some(self.handle.clone()),
            moves_window: false,
        });
        let range = visible_rows(offset.y, bounds.height, self.row_height, self.count);
        if let Some(build) = self.build.take() {
            self.rows = build(range.clone(), cx);
        }
        let visible = bounds.intersection(&cx.window.visible_area());
        cx.window.clips.push(visible);
        for (row, element) in range.zip(&mut self.rows) {
            element.layout_as_root(row, Some(width), Some(self.row_height), cx);
            let top = bounds.y + row as f32 * self.row_height - offset.y;
            let place = Rect::new(bounds.x - offset.x, top, width, self.row_height);
            element.prepaint_within(crate::layout::snap(place, cx.window.scale), cx);
        }
        cx.window.clips.pop();
        cx.prepaint_scrollbars(bounds, &self.handle, (self.content_width.is_some(), true));
    }

    fn paint(&mut self, bounds: Rect, cx: &mut App) {
        cx.scene().push_clip(bounds, 0.0);
        for row in &mut self.rows {
            row.paint(cx);
        }
        cx.scene().pop_clip();
        cx.paint_scrollbars(bounds, &self.handle, (self.content_width.is_some(), true));
    }
}

impl IntoElement for List {
    fn into_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rows_in_view_are_built() {
        assert_eq!(visible_rows(0.0, 100.0, 20.0, 1000), 0..5);
        assert_eq!(visible_rows(30.0, 100.0, 20.0, 1000), 1..7);
        assert_eq!(visible_rows(30.0, 100.0, 20.0, 4), 1..4);
        assert_eq!(visible_rows(30.0, 100.0, 20.0, 0), 0..0);
    }
}
