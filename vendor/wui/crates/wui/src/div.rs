use std::rc::Rc;

use taffy::{NodeId, Overflow};
use web_time::{Duration, Instant};
use wui_scene::{Color, Edges, Point, Primitive, Quad, Rect, Shadow, Size, Transform};

use crate::SharedString;
use crate::app::App;
use crate::element::{AnyElement, Element, ElementId, GlobalId, IntoElement, ParentElement};
use crate::event::{ClickEvent, CursorStyle, DragEvent, KeyEvent, MouseEvent, PinchEvent, ScrollEvent};
use crate::frame::{AccessNode, ActionListener, Focusable, Hitbox, KeyListener, KeyNode, Role};
use crate::keymap::Action;
use crate::motion::{self, Motion};
use crate::overlay::Overlay;
use crate::scroll::ScrollHandle;
use crate::style::{LayoutStyled, Styled, TextProps, Visual};
use crate::window::{FocusHandle, FocusId};

const SCROLLBAR_WIDTH: f32 = 6.0;
const SCROLLBAR_MIN_LENGTH: f32 = 28.0;
/// Time scroll bars take to appear.
const SCROLLBAR_FADE: Duration = Duration::from_millis(140);
/// Time the box behind a child takes to get to another one.
const INDICATOR: Duration = Duration::from_millis(180);

type Listener<E> = Rc<dyn Fn(&E, &mut App)>;
type Tooltip = Rc<dyn Fn(&mut App) -> AnyElement>;

/// Mouse listeners of one element.
#[derive(Clone, Default)]
pub(crate) struct Listeners {
    pub(crate) click: Vec<Listener<ClickEvent>>,
    pub(crate) right_click: Vec<Listener<ClickEvent>>,
    pub(crate) middle_click: Vec<Listener<ClickEvent>>,
    pub(crate) mouse_down: Vec<Listener<MouseEvent>>,
    pub(crate) mouse_up: Vec<Listener<MouseEvent>>,
    pub(crate) mouse_move: Vec<Listener<MouseEvent>>,
    pub(crate) drag: Vec<Listener<DragEvent>>,
    pub(crate) right_drag: Vec<Listener<DragEvent>>,
    pub(crate) scroll: Vec<Listener<ScrollEvent>>,
    pub(crate) pinch: Vec<Listener<PinchEvent>>,
    pub(crate) hover: Vec<Rc<dyn Fn(bool, &mut App)>>,
    pub(crate) tooltip: Option<Tooltip>,
}

impl Listeners {
    /// Whether a click does anything, also when only the press or the release is listened to.
    fn reacts_to_click(&self) -> bool {
        !self.click.is_empty() || !self.mouse_down.is_empty() || !self.mouse_up.is_empty()
    }

    fn is_empty(&self) -> bool {
        self.click.is_empty()
            && self.right_click.is_empty()
            && self.middle_click.is_empty()
            && self.mouse_down.is_empty()
            && self.mouse_up.is_empty()
            && self.mouse_move.is_empty()
            && self.drag.is_empty()
            && self.right_drag.is_empty()
            && self.scroll.is_empty()
            && self.pinch.is_empty()
            && self.hover.is_empty()
            && self.tooltip.is_none()
    }
}

/// Behavior of an element. Shared by all elements that react to input.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches set by builder methods"
)]
pub struct Interactivity {
    id: Option<ElementId>,
    listeners: Listeners,
    keys: Vec<KeyListener>,
    captured_keys: Vec<KeyListener>,
    actions: Vec<(Action, ActionListener)>,
    context: Option<&'static str>,
    focus: Option<FocusHandle>,
    focus_on_click: bool,
    focus_on_tab: bool,
    cursor: Option<CursorStyle>,
    access: Option<(Role, SharedString)>,
    access_value: Option<SharedString>,
    occlude: bool,
    moves_window: bool,
    group: bool,
    disabled: bool,
    checked: Option<bool>,
    hover: Option<Box<Visual>>,
    group_hover: Option<Box<Visual>>,
    active: Option<Box<Visual>>,
    focused: Option<Box<Visual>>,
    focus_visible: Option<Box<Visual>>,
    checked_style: Option<Box<Visual>>,
    disabled_style: Option<Box<Visual>>,
    transition: Option<Duration>,
    motion: Option<Motion>,
    follow: Option<Duration>,
}

impl std::fmt::Debug for Interactivity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Interactivity")
            .field("id", &self.id)
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

/// Methods for reacting to input and for looks that depend on the state of an element.
pub trait InteractiveElement: Sized {
    /// The behavior the methods change.
    fn interactivity(&mut self) -> &mut Interactivity;

    /// Names the element among its siblings, so its state follows it when siblings are added or removed.
    fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.interactivity().id = Some(id.into());
        self
    }

    /// Reacts to a click, or to Enter and Space when focused.
    fn on_click(mut self, listener: impl Fn(&ClickEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.click.push(Rc::new(listener));
        self
    }

    /// Reacts to a click with the secondary button.
    fn on_right_click(mut self, listener: impl Fn(&ClickEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.right_click.push(Rc::new(listener));
        self
    }

    /// Reacts to a click with the middle button.
    fn on_middle_click(mut self, listener: impl Fn(&ClickEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.middle_click.push(Rc::new(listener));
        self
    }

    /// Reacts to any mouse button going down.
    fn on_mouse_down(mut self, listener: impl Fn(&MouseEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.mouse_down.push(Rc::new(listener));
        self
    }

    /// Reacts to any mouse button being released.
    fn on_mouse_up(mut self, listener: impl Fn(&MouseEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.mouse_up.push(Rc::new(listener));
        self
    }

    /// Reacts to the mouse moving over the element.
    fn on_mouse_move(mut self, listener: impl Fn(&MouseEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.mouse_move.push(Rc::new(listener));
        self
    }

    /// Reacts to the left button going down here and to everything until it is released, even outside.
    fn on_drag(mut self, listener: impl Fn(&DragEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.drag.push(Rc::new(listener));
        self
    }

    /// Reacts to dragging with the secondary button.
    ///
    /// The drag starts when the mouse has moved a little, and only then: a press without movement is a click for
    /// [`on_right_click`](Self::on_right_click), which is not called after a drag.
    fn on_right_drag(mut self, listener: impl Fn(&DragEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.right_drag.push(Rc::new(listener));
        self
    }

    /// Reacts to scrolling instead of the element's own scrolling and that of its parents.
    fn on_scroll(mut self, listener: impl Fn(&ScrollEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.scroll.push(Rc::new(listener));
        self
    }

    /// Reacts to a magnification gesture.
    fn on_pinch(mut self, listener: impl Fn(&PinchEvent, &mut App) + 'static) -> Self {
        self.interactivity().listeners.pinch.push(Rc::new(listener));
        self
    }

    /// Reacts to the mouse entering (`true`) and leaving (`false`).
    fn on_hover(mut self, listener: impl Fn(bool, &mut App) + 'static) -> Self {
        self.interactivity().listeners.hover.push(Rc::new(listener));
        self
    }

    /// Reacts to keys while this element or something inside has focus.
    ///
    /// The event continues to elements further out unless the listener calls [`App::stop_propagation`].
    fn on_key_down(mut self, listener: impl Fn(&KeyEvent, &mut App) + 'static) -> Self {
        self.interactivity().keys.push(Rc::new(listener));
        self
    }

    /// Like [`on_key_down`](Self::on_key_down), but before keyboard shortcuts are looked up.
    ///
    /// This is for content with a keyboard of its own, such as a terminal. Keys for which the listener calls
    /// [`App::stop_propagation`] are neither shortcuts nor text.
    fn on_key_capture(mut self, listener: impl Fn(&KeyEvent, &mut App) + 'static) -> Self {
        self.interactivity().captured_keys.push(Rc::new(listener));
        self
    }

    /// Handles an action while this element or something inside has focus.
    fn on_action(mut self, action: Action, listener: impl Fn(&mut App) + 'static) -> Self {
        self.interactivity().actions.push((action, Rc::new(listener)));
        self
    }

    /// Names the area for key bindings that only work here.
    fn key_context(mut self, context: &'static str) -> Self {
        self.interactivity().context = Some(context);
        self
    }

    /// Lets the element receive keyboard focus through a handle, by clicking and with the Tab key.
    fn track_focus(mut self, handle: &FocusHandle) -> Self {
        let interactivity = self.interactivity();
        interactivity.focus = Some(handle.clone());
        interactivity.focus_on_click = true;
        interactivity.focus_on_tab = true;
        self
    }

    /// Like [`track_focus`](Self::track_focus), but the Tab key skips the element.
    fn track_focus_without_tab(mut self, handle: &FocusHandle) -> Self {
        let interactivity = self.interactivity();
        interactivity.focus = Some(handle.clone());
        interactivity.focus_on_click = true;
        self
    }

    /// Lets the Tab key reach the element. Clicking does not take the focus away from elsewhere.
    fn tab_stop(mut self) -> Self {
        self.interactivity().focus_on_tab = true;
        self
    }

    /// Mouse cursor over the element.
    fn cursor(mut self, cursor: CursorStyle) -> Self {
        self.interactivity().cursor = Some(cursor);
        self
    }

    /// Describes the element to assistive technology.
    fn role(mut self, role: Role, label: impl Into<SharedString>) -> Self {
        self.interactivity().access = Some((role, label.into()));
        self
    }

    /// Tells assistive technology what the element contains, such as the text of a field.
    fn access_value(mut self, value: impl Into<SharedString>) -> Self {
        self.interactivity().access_value = Some(value.into());
        self
    }

    /// Shows an element after the mouse has rested here for a moment.
    fn tooltip<E: IntoElement>(mut self, build: impl Fn(&mut App) -> E + 'static) -> Self {
        self.interactivity().listeners.tooltip = Some(Rc::new(move |cx| build(cx).into_element()));
        self
    }

    /// Keeps the mouse from reaching what is below.
    fn occlude(mut self) -> Self {
        self.interactivity().occlude = true;
        self
    }

    /// Moves the window when dragged and zooms it on a double click.
    fn moves_window(mut self) -> Self {
        self.interactivity().moves_window = true;
        self
    }

    /// Makes [`group_hover`](Self::group_hover) of elements inside react to the mouse being over this element.
    fn group(mut self) -> Self {
        self.interactivity().group = true;
        self
    }

    /// Turns off reactions to input.
    fn disabled(mut self, disabled: bool) -> Self {
        self.interactivity().disabled = disabled;
        self
    }

    /// Marks the element as on or off, selected or not.
    fn checked(mut self, checked: bool) -> Self {
        self.interactivity().checked = Some(checked);
        self
    }

    /// Looks while the mouse is over the element.
    fn hover(mut self, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.interactivity().hover = Some(Box::new(style(Visual::default())));
        self
    }

    /// Looks while the mouse is over the closest [`group`](Self::group) around the element.
    fn group_hover(mut self, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.interactivity().group_hover = Some(Box::new(style(Visual::default())));
        self
    }

    /// Looks while the mouse button is held on the element.
    fn active(mut self, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.interactivity().active = Some(Box::new(style(Visual::default())));
        self
    }

    /// Looks while the element has keyboard focus.
    fn focus(mut self, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.interactivity().focused = Some(Box::new(style(Visual::default())));
        self
    }

    /// Looks while the element has keyboard focus that was moved there with the keyboard.
    fn focus_visible(mut self, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.interactivity().focus_visible = Some(Box::new(style(Visual::default())));
        self
    }

    /// Looks while [`checked`](Self::checked) is true.
    fn checked_style(mut self, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.interactivity().checked_style = Some(Box::new(style(Visual::default())));
        self
    }

    /// Looks while the element is [`disabled`](Self::disabled).
    fn disabled_style(mut self, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.interactivity().disabled_style = Some(Box::new(style(Visual::default())));
        self
    }

    /// Moves between the looks of different states.
    fn transition(mut self, milliseconds: u64) -> Self {
        self.interactivity().transition = Some(Duration::from_millis(milliseconds));
        self
    }

    /// Appears and disappears with a movement. The element needs an [`id`](Self::id), and cannot be inside of another
    /// one that also has a movement.
    fn motion(mut self, motion: Motion) -> Self {
        self.interactivity().motion = Some(motion);
        self
    }

    /// Glides up or down to a new place when the elements around it change.
    fn glide(mut self, milliseconds: u64) -> Self {
        self.interactivity().follow = Some(Duration::from_millis(milliseconds));
        self
    }
}

/// Looks of an element on their way to a new state.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    background: Color,
    border: Color,
    text: Color,
    opacity: f32,
    scale: f32,
    shift: Point,
}

#[derive(Debug, Clone, Copy, Default)]
struct Transition {
    from: Option<Look>,
    to: Option<Look>,
    started: Option<Instant>,
}

impl Look {
    fn mix(self, other: Self, amount: f32) -> Self {
        Self {
            background: self.background.mix(other.background, amount),
            border: self.border.mix(other.border, amount),
            text: self.text.mix(other.text, amount),
            opacity: motion::mix(self.opacity, other.opacity, amount),
            scale: motion::mix(self.scale, other.scale, amount),
            shift: Point::new(
                motion::mix(self.shift.x, other.shift.x, amount),
                motion::mix(self.shift.y, other.shift.y, amount),
            ),
        }
    }
}

/// A box with a style, behavior and children; what nearly everything is made of.
#[derive(Debug, Default)]
pub struct Div {
    layout: taffy::Style,
    visual: Visual,
    text: TextProps,
    interactivity: Interactivity,
    children: Vec<AnyElement>,
    scroll: Option<ScrollHandle>,
    scroll_x: bool,
    scroll_y: bool,
    overlay: Option<Overlay>,
    overlay_index: Option<usize>,
    indicator: Option<Indicator>,
}

/// A box behind one of the children, which glides to another one.
#[derive(Debug)]
struct Indicator {
    child: usize,
    visual: Visual,
}

#[derive(Debug, Clone, Copy, Default)]
struct IndicatorState {
    child: Option<usize>,
    start: Rect,
    current: Rect,
    started: Option<Instant>,
}

/// Vertical position of an element that glides.
#[derive(Debug, Clone, Copy, Default)]
struct Glide {
    place: Option<f32>,
    distance: f32,
    started: Option<Instant>,
}

/// Creates an empty box whose children are stacked vertically.
pub fn div() -> Div {
    Div {
        layout: taffy::Style {
            display: taffy::Display::Block,
            ..taffy::Style::default()
        },
        ..Div::default()
    }
}

impl Styled for Div {
    fn visual(&mut self) -> &mut Visual {
        &mut self.visual
    }
}

impl LayoutStyled for Div {
    fn layout_style(&mut self) -> &mut taffy::Style {
        &mut self.layout
    }

    fn text_props(&mut self) -> &mut TextProps {
        &mut self.text
    }
}

impl InteractiveElement for Div {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

impl ParentElement for Div {
    fn push_child(&mut self, child: AnyElement) {
        self.children.push(child);
    }
}

impl IntoElement for Div {
    fn into_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}

impl Div {
    /// Lets the content scroll vertically.
    #[must_use]
    pub fn scroll_y(mut self) -> Self {
        self.scroll_y = true;
        self.layout.overflow.y = Overflow::Scroll;
        self.layout.overflow.x = Overflow::Hidden;
        self
    }

    /// Lets the content scroll in both directions.
    #[must_use]
    pub fn scroll_both(mut self) -> Self {
        self.scroll_x = true;
        self.scroll_y = true;
        self.layout.overflow = taffy::Point {
            x: Overflow::Scroll,
            y: Overflow::Scroll,
        };
        self
    }

    /// Lets the content scroll horizontally.
    #[must_use]
    pub fn scroll_x(mut self) -> Self {
        self.scroll_x = true;
        self.layout.overflow.x = Overflow::Scroll;
        self.layout.overflow.y = Overflow::Hidden;
        self
    }

    /// Uses a handle to read and change the scroll position.
    #[must_use]
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.scroll = Some(handle.clone());
        self
    }

    /// Shows an overlay positioned relative to this element.
    #[must_use]
    pub fn overlay(mut self, overlay: Overlay) -> Self {
        self.overlay = Some(overlay);
        self
    }

    /// Shows an overlay when there is one.
    #[must_use]
    pub fn maybe_overlay(mut self, overlay: Option<Overlay>) -> Self {
        self.overlay = overlay;
        self
    }

    /// Marks one of the children with a box behind it, which glides there from the child that was marked before.
    #[must_use]
    pub fn indicator(mut self, child: Option<usize>, style: impl FnOnce(Visual) -> Visual) -> Self {
        self.indicator = child.map(|child| Indicator {
            child,
            visual: style(Visual::default()),
        });
        self
    }

    fn paint_indicator(&self, id: GlobalId, cx: &mut App) {
        let Some(indicator) = &self.indicator else { return };
        let Some(target) = self.children.get(indicator.child).map(AnyElement::bounds) else {
            return;
        };
        let now = cx.now();
        let is_calm = cx.reduces_motion();
        let state = cx.window.state::<IndicatorState>(id);
        if state.child != Some(indicator.child) {
            state.started = state.child.filter(|_| !is_calm).map(|_| now);
            state.start = state.current;
            state.child = Some(indicator.child);
        }
        let passed = state
            .started
            .map_or(1.0, |started| motion::progress(started, INDICATOR, now));
        state.current = motion::mix_rect(state.start, target, motion::ease_out(passed));
        let bounds = state.current;
        let visual = &indicator.visual;
        let radii = visual.radii.unwrap_or_default();
        cx.scene().push(Primitive::Quad(Quad {
            rect: bounds,
            background: visual.background.unwrap_or(Color::TRANSPARENT),
            radii,
            ..Quad::default()
        }));
        if passed < 1.0 {
            cx.refresh();
        }
    }

    /// Distance of the element from its place now.
    fn offset(&self, id: GlobalId, bounds: Rect, shift: Point, cx: &mut App) -> Point {
        let Some(duration) = self.interactivity.follow.filter(|_| !cx.reduces_motion()) else {
            return shift;
        };
        let now = cx.now();
        let glide = cx.window.state::<Glide>(id);
        let left = |glide: &Glide| {
            let passed = glide
                .started
                .map_or(1.0, |started| motion::progress(started, duration, now));
            glide.distance * (1.0 - motion::ease_out(passed))
        };
        let moved = glide.place.map_or(0.0, |place| place - bounds.y);
        if moved.abs() > 0.5 {
            glide.distance = left(glide) + moved;
            glide.started = Some(now);
        }
        glide.place = Some(bounds.y);
        let distance = left(glide);
        if distance.abs() > 0.0 {
            cx.refresh();
        }
        Point::new(shift.x, shift.y + distance)
    }

    fn scrolls(&self) -> bool {
        self.scroll_x || self.scroll_y
    }

    fn clips(&self) -> bool {
        self.layout.overflow.x != Overflow::Visible || self.layout.overflow.y != Overflow::Visible
    }

    fn focus_id(&self, id: GlobalId) -> Option<FocusId> {
        let interactivity = &self.interactivity;
        if interactivity.disabled {
            return None;
        }
        match &interactivity.focus {
            Some(handle) => Some(handle.0),
            None if interactivity.focus_on_tab => Some(FocusId::Element(id)),
            None => None,
        }
    }

    fn resolve(&self, id: GlobalId, cx: &App) -> Visual {
        let interactivity = &self.interactivity;
        let window = &cx.window;
        let mut visual = self.visual.clone();
        let mut apply = |style: &Option<Box<Visual>>, condition: bool| {
            if let Some(style) = style
                && condition
            {
                visual.refine(style);
            }
        };
        if interactivity.disabled {
            apply(&interactivity.checked_style, interactivity.checked == Some(true));
            apply(&interactivity.disabled_style, true);
            return visual;
        }
        let hovered = window.hovered.contains(&id);
        let group_hovered = window.groups.last().is_some_and(|group| window.hovered.contains(group));
        let focused = self.focus_id(id).is_some_and(|focus| window.focused == Some(focus));
        apply(&interactivity.group_hover, group_hovered);
        apply(&interactivity.hover, hovered);
        apply(&interactivity.checked_style, interactivity.checked == Some(true));
        apply(&interactivity.active, hovered && window.pressed.contains(&id));
        apply(&interactivity.focused, focused);
        apply(&interactivity.focus_visible, focused && window.focus_visible);
        visual
    }

    /// Looks to paint now, on the way from the previous state when there is a transition.
    fn look(&self, id: GlobalId, visual: &Visual, cx: &mut App) -> Look {
        let target = Look {
            background: visual.background.unwrap_or(Color::TRANSPARENT),
            border: visual.border_color.unwrap_or(Color::TRANSPARENT),
            text: visual.color.unwrap_or(cx.window.color),
            opacity: visual.opacity.unwrap_or(1.0),
            scale: visual.scale.unwrap_or(1.0),
            shift: visual.shift.unwrap_or_default(),
        };
        let Some(duration) = self.interactivity.transition else {
            return target;
        };
        let now = cx.now();
        let is_calm = cx.reduces_motion();
        let transition = cx.window.state::<Transition>(id);
        let progress = transition
            .started
            .map_or(1.0, |started| motion::progress(started, duration, now));
        let mut current = match (transition.from, transition.to) {
            (Some(from), Some(to)) => from.mix(to, motion::ease_out(progress)),
            _ => target,
        };
        if is_calm {
            (current.scale, current.shift) = (target.scale, target.shift);
        }
        if transition.to != Some(target) {
            *transition = Transition {
                from: Some(current),
                to: Some(target),
                started: Some(now),
            };
            if current != target {
                cx.refresh();
            }
        } else if progress < 1.0 {
            cx.refresh();
        }
        current
    }

    fn border_widths(&self) -> Edges {
        let width = |value: taffy::LengthPercentage| match value.expand() {
            taffy::ExpandedLengthPercentage::Length(length) => length,
            _ => 0.0,
        };
        Edges {
            top: width(self.layout.border.top),
            right: width(self.layout.border.right),
            bottom: width(self.layout.border.bottom),
            left: width(self.layout.border.left),
        }
    }

    fn paint_box(&self, bounds: Rect, visual: &Visual, look: Look, cx: &mut App) {
        let radii = visual.radii.unwrap_or_default();
        for shadow in visual.shadow.iter().flatten() {
            cx.scene().push(Primitive::Shadow(Shadow {
                rect: bounds.inflate(shadow.spread).translate(shadow.offset),
                radius: radii.top_left + shadow.spread,
                blur: shadow.blur,
                color: shadow.color,
            }));
        }
        cx.scene().push(Primitive::Quad(Quad {
            rect: bounds,
            background: look.background,
            border_color: look.border,
            border: self.border_widths(),
            radii,
        }));
    }
}

/// The movable part of a scroll bar.
fn scrollbar_thumb(bounds: Rect, handle: &ScrollHandle, vertical: bool) -> Rect {
    let (offset, max, content) = (handle.offset(), handle.max_offset(), handle.content());
    let along = |start: f32, visible: f32, content: f32, offset: f32, max: f32| {
        let track = visible - 4.0;
        let length = (track * visible / content.max(1.0)).clamp(SCROLLBAR_MIN_LENGTH.min(track), track);
        let position = if max > 0.0 { offset / max } else { 0.0 };
        (start + 2.0 + (track - length) * position, length)
    };
    if vertical {
        let (start, length) = along(bounds.y, bounds.height, content.height, offset.y, max.y);
        Rect::new(bounds.right() - SCROLLBAR_WIDTH - 2.0, start, SCROLLBAR_WIDTH, length)
    } else {
        let (start, length) = along(bounds.x, bounds.width, content.width, offset.x, max.x);
        Rect::new(start, bounds.bottom() - SCROLLBAR_WIDTH - 2.0, length, SCROLLBAR_WIDTH)
    }
}

impl App {
    /// Paints the scroll bars of the current element while the mouse is over it.
    pub(crate) fn paint_scrollbars(&mut self, bounds: Rect, handle: &ScrollHandle, axes: (bool, bool)) {
        let Some(color) = self.window.scrollbar else { return };
        let id = self.window.current_id;
        let max = handle.max_offset();
        for (enabled, vertical, name) in [
            (axes.0 && max.x > 0.5, false, "scrollbar-x"),
            (axes.1 && max.y > 0.5, true, "scrollbar-y"),
        ] {
            let held = self.window.hovered.contains(&id.child(&name));
            let is_wanted = enabled && (held || self.window.hovered.contains(&id));
            let amount = self.moving(id.child(&name), f32::from(u8::from(is_wanted)), SCROLLBAR_FADE);
            if enabled && amount > 0.0 {
                let thumb = scrollbar_thumb(bounds, handle, vertical);
                let color = if held { color.opacity(1.6) } else { color };
                let radius = SCROLLBAR_WIDTH * 0.5;
                self.window.scene.fill(thumb, color.opacity(amount), radius);
            }
        }
    }

    /// Registers the scroll bars of an element that scrolls, so their thumbs can be dragged.
    pub(crate) fn prepaint_scrollbars(&mut self, bounds: Rect, handle: &ScrollHandle, axes: (bool, bool)) {
        if self.window.scrollbar.is_none() {
            return;
        }
        let max = handle.max_offset();
        for (enabled, vertical, name) in [
            (axes.0 && max.x > 0.5, false, "scrollbar-x"),
            (axes.1 && max.y > 0.5, true, "scrollbar-y"),
        ] {
            if !enabled {
                continue;
            }
            let id = self.window.current_id.child(&name);
            let thumb = scrollbar_thumb(bounds, handle, vertical);
            self.window.next.hitboxes.push(Hitbox {
                id,
                bounds: thumb,
                visible: thumb.inflate(2.0).intersection(&self.window.visible_area()),
                occlude: false,
                cursor: Some(CursorStyle::Default),
                scroll: None,
                moves_window: false,
            });
            let handle = handle.clone();
            let drag: Listener<DragEvent> = Rc::new(move |event, cx| {
                let max = handle.max_offset();
                let delta = if vertical {
                    let room = bounds.height - 4.0 - event.bounds.height;
                    Point::new(0.0, event.delta.y * max.y / room.max(1.0))
                } else {
                    let room = bounds.width - 4.0 - event.bounds.width;
                    Point::new(event.delta.x * max.x / room.max(1.0), 0.0)
                };
                handle.scroll_by(delta);
                cx.refresh();
            });
            let listeners = Listeners {
                drag: vec![drag],
                ..Listeners::default()
            };
            self.window.next.listeners.insert(id, Rc::new(listeners));
        }
    }
}

impl Element for Div {
    fn key(&self) -> Option<ElementId> {
        self.interactivity.id.clone()
    }

    fn layout(&mut self, cx: &mut App) -> NodeId {
        let previous = cx.window.text.clone();
        cx.window.text.refine(&self.text);
        let mut nodes = Vec::with_capacity(self.children.len());
        for (index, child) in self.children.iter_mut().enumerate() {
            nodes.push(child.layout(index, cx));
        }
        cx.window.text = previous;
        cx.window.layout.node(self.layout.clone(), &nodes)
    }

    fn prepaint(&mut self, bounds: Rect, cx: &mut App) {
        let id = cx.window.current_id;
        let mut origin = bounds.origin();
        if self.scrolls() {
            let handle = self
                .scroll
                .get_or_insert_with(|| cx.window.state::<ScrollHandle>(id).clone())
                .clone();
            let content = cx
                .window
                .current_node
                .map_or_else(Size::default, |node| cx.window.layout.content_size(node));
            let offset = handle.update(bounds, content);
            origin = Point::new(origin.x - offset.x, origin.y - offset.y);
        }
        let interactivity = &self.interactivity;
        let reacts = !interactivity.disabled && !interactivity.listeners.is_empty();
        let needs_hitbox = reacts
            || interactivity.occlude
            || interactivity.moves_window
            || interactivity.group
            || interactivity.cursor.is_some()
            || interactivity.hover.is_some()
            || interactivity.focus_on_click
            || self.scrolls();
        if needs_hitbox {
            cx.window.next.hitboxes.push(Hitbox {
                id,
                bounds,
                visible: bounds.intersection(&cx.window.visible_area()),
                occlude: interactivity.occlude,
                cursor: interactivity.cursor.filter(|_| !interactivity.disabled),
                scroll: self.scroll.clone().filter(|_| self.scroll_x || self.scroll_y),
                moves_window: interactivity.moves_window,
            });
        }
        if let Some(overlay) = self.overlay.take() {
            let previous = cx.window.text.clone();
            cx.window.text.refine(&self.text);
            self.overlay_index = Some(cx.defer_overlay(overlay, bounds));
            cx.window.text = previous;
        }
        let clips = self.clips();
        if clips {
            let visible = bounds.intersection(&cx.window.visible_area());
            cx.window.clips.push(visible);
        }
        for child in &mut self.children {
            child.prepaint(origin, cx);
        }
        if clips {
            cx.window.clips.pop();
        }
        if let Some(handle) = self.scroll.clone().filter(|_| self.scroll_x || self.scroll_y) {
            cx.prepaint_scrollbars(bounds, &handle, (self.scroll_x, self.scroll_y));
        }
    }

    fn paint(&mut self, bounds: Rect, cx: &mut App) {
        let id = cx.window.current_id;
        match self.interactivity.motion {
            Some(motion) => cx.paint_present(id, motion, bounds.center(), |cx| self.paint_all(id, bounds, cx)),
            None => self.paint_all(id, bounds, cx),
        }
    }
}

impl Div {
    fn paint_all(&mut self, id: GlobalId, bounds: Rect, cx: &mut App) {
        let visual = self.resolve(id, cx);
        let look = self.look(id, &visual, cx);
        let focus = self.focus_id(id);
        let interactivity = &mut self.interactivity;

        let around = (cx.window.access_parent, cx.window.access_focus);
        cx.window.access_focus = focus.or(around.1);
        if let Some((role, label)) = interactivity.access.take() {
            cx.window.access_parent = Some(cx.window.next.access.len());
            cx.window.next.access.push(AccessNode {
                id,
                role,
                label,
                bounds,
                enabled: !interactivity.disabled,
                checked: interactivity.checked,
                value: interactivity.access_value.take(),
                parent: around.0,
                focus: cx.window.access_focus,
                takes_focus: focus.is_some(),
                is_clickable: interactivity.listeners.reacts_to_click(),
            });
        }
        let previous_node = cx.window.key_node;
        let handles_keys = interactivity.context.is_some()
            || !interactivity.keys.is_empty()
            || !interactivity.captured_keys.is_empty()
            || !interactivity.actions.is_empty();
        if handles_keys || focus.is_some() || cx.window.next.keys.is_empty() {
            cx.window.next.keys.push(KeyNode {
                parent: previous_node,
                context: interactivity.context,
                keys: std::mem::take(&mut interactivity.keys),
                captured_keys: std::mem::take(&mut interactivity.captured_keys),
                actions: std::mem::take(&mut interactivity.actions),
            });
            cx.window.key_node = Some(cx.window.next.keys.len() - 1);
        }
        if let (Some(focus), Some(node)) = (focus, cx.window.key_node) {
            cx.window.next.focusables.push(Focusable {
                focus,
                id,
                node,
                bounds,
                on_click: interactivity.focus_on_click,
                on_tab: interactivity.focus_on_tab,
                layer: cx.window.layer,
            });
        }
        if !interactivity.disabled && !interactivity.listeners.is_empty() {
            let listeners = std::mem::take(&mut interactivity.listeners);
            cx.window.next.listeners.insert(id, Rc::new(listeners));
        }
        let is_group = interactivity.group;
        if let Some(index) = self.overlay_index
            && let Some(Some(deferred)) = cx.window.deferred.get_mut(index)
        {
            deferred.key_parent = cx.window.key_node;
        }

        let transform = Transform {
            scale: look.scale,
            pivot: bounds.center(),
            offset: self.offset(id, bounds, look.shift, cx),
        };
        let start = cx.window.scene.position();
        let opacity = cx.window.scene.opacity();
        cx.window.scene.set_opacity(opacity * look.opacity);
        let previous_color = std::mem::replace(&mut cx.window.color, look.text);
        self.paint_box(bounds, &visual, look, cx);
        if cx.window.first_box.is_none() {
            cx.window.first_box = Some(cx.window.scene.position());
        }
        self.paint_indicator(id, cx);
        if is_group {
            cx.window.groups.push(id);
        }
        let clips = self.clips();
        if clips {
            let border = self.border_widths();
            let radius = visual.radii.map_or(0.0, |radii| radii.top_left);
            cx.scene()
                .push_clip(bounds.inset(border), (radius - border.top).max(0.0));
        }
        let visible = cx.window.scene.clip().rect;
        for child in &mut self.children {
            // Children of scrolling elements that are out of sight cost nothing.
            if !clips || child.bounds().is_empty() || child.bounds().intersects(&visible) {
                child.paint(cx);
            }
        }
        if clips {
            cx.scene().pop_clip();
        }
        if let Some(handle) = self.scroll.clone().filter(|_| self.scrolls()) {
            cx.paint_scrollbars(bounds, &handle, (self.scroll_x, self.scroll_y));
        }
        if is_group {
            cx.window.groups.pop();
        }
        cx.window.color = previous_color;
        cx.window.scene.set_opacity(opacity);
        if !transform.is_identity() {
            let picture = cx.window.scene.take(start);
            cx.window.scene.replay(&picture, &transform, 1.0);
        }
        cx.window.key_node = previous_node;
        (cx.window.access_parent, cx.window.access_focus) = around;
    }
}
