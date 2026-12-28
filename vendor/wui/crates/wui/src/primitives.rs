use std::rc::Rc;

use crate::SharedString;
use crate::app::App;
use crate::div::{Div, InteractiveElement, div};
use crate::element::ElementId;
use crate::event::{CursorStyle, DragEvent, KeyEvent};
use crate::frame::Role;

/// Something to press with the mouse, or with Enter and Space when focused. `label` is its accessible name.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Div {
    div().id(id).role(Role::Button, label).tab_stop()
}

/// A switch. The application draws the two states with [`checked_style`](InteractiveElement::checked_style).
pub fn toggle(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Div {
    div().id(id).role(Role::Switch, label).tab_stop().checked(on)
}

/// A box that can be checked.
pub fn checkbox(id: impl Into<ElementId>, label: impl Into<SharedString>, checked: bool) -> Div {
    div().id(id).role(Role::Checkbox, label).tab_stop().checked(checked)
}

/// The handle of one page among several.
pub fn tab(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Div {
    div().id(id).role(Role::Tab, label).tab_stop().checked(selected)
}

/// A bar between two panes; `on_drag` receives the movement of the mouse.
pub fn splitter(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    vertical: bool,
    on_drag: impl Fn(&DragEvent, &mut App) + 'static,
) -> Div {
    div()
        .id(id)
        .role(Role::Splitter, label)
        .cursor(if vertical {
            CursorStyle::ResizeHorizontal
        } else {
            CursorStyle::ResizeVertical
        })
        .on_drag(on_drag)
}

/// A value between 0 and 1 to set by dragging, or in steps with the arrow keys when focused. The application draws it.
pub fn slider(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    value: f32,
    step: f32,
    on_change: impl Fn(f32, &mut App) + 'static,
) -> Div {
    let on_change = Rc::new(on_change);
    let dragged = Rc::clone(&on_change);
    div()
        .id(id)
        .role(Role::Slider, label)
        .tab_stop()
        .cursor(CursorStyle::Pointer)
        .on_drag(move |event, cx| {
            let part = (event.position.x - event.bounds.x) / event.bounds.width.max(1.0);
            dragged(part.clamp(0.0, 1.0), cx);
        })
        .on_key_down(move |event: &KeyEvent, cx| {
            let next = match event.key.as_str() {
                "left" | "down" => value - step,
                "right" | "up" => value + step,
                "home" => 0.0,
                "end" => 1.0,
                _ => return,
            };
            on_change(next.clamp(0.0, 1.0), cx);
            cx.stop_propagation();
        })
}
