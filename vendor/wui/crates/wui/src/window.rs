use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::rc::Rc;

use taffy::NodeId;
use web_time::{Duration, Instant};
use wui_scene::{Color, Point, Rect, ScaleFactor, Scene, Size};
use wui_text::Wrap;

use crate::app::{App, PlatformRequest};
use crate::element::GlobalId;
use crate::event::{
    ClickEvent, CursorStyle, DragEvent, DragPhase, KeyEvent, Modifiers, MouseButton, MouseEvent, PinchEvent,
    ScrollEvent, TextInput,
};
use crate::frame::{AccessNode, Frame, InputTarget, Role};
use crate::keymap::{Action, Keystroke, Match};
use crate::layout::LayoutEngine;
use crate::motion::Presence;
use crate::overlay::Deferred;
use crate::scroll::ScrollHandle;
use crate::style::ResolvedText;
use crate::tooltip::Tooltip;

const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(450);
const DOUBLE_CLICK_DISTANCE: f32 = 4.0;
/// How long the first key of a sequence waits for the next one.
const SEQUENCE_TIMEOUT: Duration = Duration::from_millis(1500);

/// Which element has keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FocusId {
    Handle(u64),
    Element(GlobalId),
}

/// Gives keyboard focus to an element. Create one with [`App::focus_handle`] and attach it with
/// [`InteractiveElement::track_focus`](crate::InteractiveElement::track_focus).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FocusHandle(pub(crate) FocusId);

/// The element receiving all mouse movement while a button is held.
#[derive(Debug, Clone, Copy)]
struct Capture {
    id: GlobalId,
    button: MouseButton,
    /// Whether the element knows about the drag. A drag with the right button starts with the first real movement,
    /// so that a click stays a click.
    has_started: bool,
    bounds: Rect,
    start: Point,
    last: Point,
    click_count: u32,
}

/// The right button drags from this distance on; below, it is a click.
const DRAG_START: f32 = 4.0;

#[derive(Debug, Clone, Copy)]
struct Press {
    time: Instant,
    position: Point,
    button: MouseButton,
    count: u32,
}

/// Everything about the window and the frame being built.
#[expect(clippy::struct_excessive_bools, reason = "independent flags of one window")]
pub(crate) struct Window {
    pub(crate) size: Size,
    pub(crate) scale: ScaleFactor,
    pub(crate) active: bool,
    pub(crate) maximized: bool,
    pub(crate) reduced_motion: bool,
    pub(crate) needs_frame: bool,

    // The frame being built.
    pub(crate) scene: Scene,
    pub(crate) layout: LayoutEngine,
    pub(crate) next: Frame,
    pub(crate) current_id: GlobalId,
    pub(crate) current_node: Option<NodeId>,
    pub(crate) text: ResolvedText,
    pub(crate) color: Color,
    pub(crate) clips: Vec<Rect>,
    pub(crate) groups: Vec<GlobalId>,
    pub(crate) key_node: Option<usize>,
    /// Index of the closest element for assistive technology around the current one, and its focus.
    pub(crate) access_parent: Option<usize>,
    pub(crate) access_focus: Option<FocusId>,
    pub(crate) layer: usize,
    pub(crate) deferred: Vec<Option<Deferred>>,

    // The last finished frame and the state between frames.
    pub(crate) frame: Frame,
    pub(crate) frame_number: u64,
    states: HashMap<(GlobalId, TypeId), (Box<dyn Any>, u64)>,
    pub(crate) mouse: Option<Point>,
    pub(crate) modifiers: Modifiers,
    pub(crate) hovered: Vec<GlobalId>,
    pub(crate) pressed: Vec<GlobalId>,
    capture: Option<Capture>,
    held_keys: Vec<String>,
    last_press: Option<Press>,
    pub(crate) focused: Option<FocusId>,
    /// Whether focus was last moved with the keyboard, so it should be visible.
    pub(crate) focus_visible: bool,
    pub(crate) next_focus: u64,
    propagate: bool,
    pending_keys: Vec<Keystroke>,
    pending_since: Option<Instant>,
    pub(crate) tooltip: Tooltip,
    pub(crate) presence: Presence,
    /// Where the content of the first box painted since this was cleared begins in the scene.
    pub(crate) first_box: Option<usize>,
    pub(crate) scrollbar: Option<Color>,
    pub(crate) background: Color,
}

impl Window {
    pub(crate) fn new() -> Self {
        Self {
            size: Size::default(),
            scale: ScaleFactor(1.0),
            active: true,
            maximized: false,
            reduced_motion: false,
            needs_frame: true,
            scene: Scene::new(Size::default(), ScaleFactor(1.0), Color::BLACK),
            layout: LayoutEngine::new(),
            next: Frame::default(),
            current_id: GlobalId::default(),
            current_node: None,
            text: ResolvedText {
                style: wui_text::TextStyle::default(),
                align: 0.0,
                wrap: Wrap::Words,
            },
            color: Color::WHITE,
            clips: Vec::new(),
            groups: Vec::new(),
            key_node: None,
            access_parent: None,
            access_focus: None,
            layer: 0,
            deferred: Vec::new(),
            frame: Frame::default(),
            frame_number: 0,
            states: HashMap::new(),
            mouse: None,
            modifiers: Modifiers::default(),
            hovered: Vec::new(),
            pressed: Vec::new(),
            capture: None,
            held_keys: Vec::new(),
            last_press: None,
            focused: None,
            focus_visible: false,
            next_focus: 0,
            propagate: true,
            pending_keys: Vec::new(),
            pending_since: None,
            tooltip: Tooltip::default(),
            presence: Presence::default(),
            first_box: None,
            scrollbar: None,
            background: Color::BLACK,
        }
    }

    /// State of an element that survives as long as the element is drawn in every frame.
    pub(crate) fn state<S: Default + 'static>(&mut self, id: GlobalId) -> &mut S {
        let frame = self.frame_number;
        let entry = self
            .states
            .entry((id, TypeId::of::<S>()))
            .or_insert_with(|| (Box::<S>::default(), frame));
        entry.1 = frame;
        #[expect(clippy::expect_used, reason = "the type is part of the key")]
        entry.0.downcast_mut().expect("state has the type in its key")
    }

    /// The area not cut off by scrolling parents.
    pub(crate) fn visible_area(&self) -> Rect {
        self.clips
            .last()
            .copied()
            .unwrap_or(Rect::new(0.0, 0.0, self.size.width, self.size.height))
    }

    fn hits(&self) -> Vec<GlobalId> {
        let Some(mouse) = self.mouse else { return Vec::new() };
        if let Some(capture) = self.capture {
            return vec![capture.id];
        }
        self.next.hit_test(mouse)
    }

    pub(crate) fn cursor(&self) -> CursorStyle {
        self.hovered
            .iter()
            .find_map(|id| self.frame.hitbox(*id)?.cursor)
            .unwrap_or_default()
    }
}

impl App {
    /// Draws one frame and returns what should appear on screen.
    pub fn draw(&mut self) -> Scene {
        let background = self.window.background;
        self.flush();
        self.window.needs_frame = false;
        self.window.frame_number += 1;
        self.window.scene = Scene::new(self.window.size, self.window.scale, background);
        self.window.next = Frame::default();
        self.window.current_id = GlobalId::default();
        self.window.key_node = None;
        self.window.access_parent = None;
        self.window.access_focus = None;
        self.window.layout.clear();
        self.window.clips.clear();
        self.window.deferred.clear();
        let base_text = self.window.text.clone();
        let base_color = self.window.color;

        if let Some(root) = self.root.clone() {
            let mut element = root(self);
            let Size { width, height } = self.window.size;
            element.layout_as_root(0, Some(width), Some(height), self);
            element.prepaint_within(Rect::new(0.0, 0.0, width, height), self);
            self.prepaint_overlays();
            self.window.hovered = self.window.hits();
            element.paint(self);
            self.paint_overlays();
        }
        self.paint_tooltip();
        self.paint_leaving();
        self.window.text = base_text;
        self.window.color = base_color;

        self.window.frame = std::mem::take(&mut self.window.next);
        let frame = self.window.frame_number;
        self.window.states.retain(|_, (_, used)| *used == frame);
        self.text.end_frame();
        let empty = Scene::new(self.window.size, self.window.scale, background);
        std::mem::replace(&mut self.window.scene, empty)
    }

    /// Position of the mouse, unless it is outside the window.
    pub fn mouse_position(&self) -> Option<Point> {
        self.window.mouse
    }

    /// Modifier keys held right now.
    pub fn modifiers(&self) -> Modifiers {
        self.window.modifiers
    }

    /// Size of the window content in logical pixels.
    pub fn window_size(&self) -> Size {
        self.window.size
    }

    /// Physical pixels per logical pixel.
    pub fn scale(&self) -> ScaleFactor {
        self.window.scale
    }

    /// Whether the window fills the screen.
    pub fn is_window_maximized(&self) -> bool {
        self.window.maximized
    }

    /// Whether the window is in front.
    pub fn is_window_active(&self) -> bool {
        self.window.active
    }

    /// Whether the user asked the system for less movement. Decorative animations should then stand still.
    pub fn reduces_motion(&self) -> bool {
        self.window.reduced_motion
    }

    /// Tells whether the user wants less movement.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        if self.window.reduced_motion != reduced {
            self.window.reduced_motion = reduced;
            self.refresh();
        }
    }

    /// The scene being painted.
    pub fn scene(&mut self) -> &mut Scene {
        &mut self.window.scene
    }

    /// The scene and the text system together, for painting text by hand.
    pub fn scene_and_text(&mut self) -> (&mut Scene, &mut wui_text::TextSystem) {
        (&mut self.window.scene, &mut self.text)
    }

    /// Text color inherited at this point of painting.
    pub fn text_color(&self) -> Color {
        self.window.color
    }

    /// Text style inherited at this point of layout.
    pub fn text_style(&self) -> &wui_text::TextStyle {
        &self.window.text.style
    }

    /// Identity of the element being laid out or painted.
    pub fn current_id(&self) -> GlobalId {
        self.window.current_id
    }

    /// Color of scroll bars; without one they are not drawn.
    pub fn set_scrollbar_color(&mut self, color: Color) {
        self.window.scrollbar = Some(color);
    }

    /// Color behind everything.
    pub fn set_background(&mut self, color: Color) {
        self.window.background = color;
        self.refresh();
    }

    /// Creates a handle for giving keyboard focus to an element.
    pub fn focus_handle(&mut self) -> FocusHandle {
        self.window.next_focus += 1;
        FocusHandle(FocusId::Handle(self.window.next_focus))
    }

    /// The element with keyboard focus.
    pub fn focused(&self) -> Option<FocusHandle> {
        self.window.focused.map(FocusHandle)
    }

    /// Moves keyboard focus.
    pub fn focus(&mut self, handle: &FocusHandle) {
        if self.window.focused != Some(handle.0) {
            self.window.focused = Some(handle.0);
            self.refresh();
        }
    }

    /// Removes keyboard focus from everything.
    pub fn blur(&mut self) {
        self.window.focused = None;
        self.refresh();
    }

    /// Whether the element has keyboard focus.
    pub fn is_focused(&self, handle: &FocusHandle) -> bool {
        self.window.focused == Some(handle.0)
    }

    /// Directs typed text to `on_text`. Call while painting the focused element; `caret` places the input method popup.
    pub fn handle_text_input(&mut self, caret: Rect, on_text: impl Fn(TextInput, &mut App) + 'static) {
        self.window.next.input = Some(InputTarget {
            on_text: Rc::new(on_text),
            caret,
        });
    }

    /// Where the caret of the focused text field is.
    pub fn input_caret(&self) -> Option<Rect> {
        self.window.frame.input.as_ref().map(|input| input.caret)
    }

    /// Stops the current event from reaching elements further out.
    pub fn stop_propagation(&mut self) {
        self.window.propagate = false;
    }

    /// Lets the current action or click continue to elements further out, as if it had not been handled.
    pub fn propagate(&mut self) {
        self.window.propagate = true;
    }

    /// Elements visible to assistive technology in the last frame.
    pub fn access_nodes(&self) -> &[crate::frame::AccessNode] {
        &self.window.frame.access
    }

    /// Index of the element for assistive technology that has the focus.
    pub(crate) fn focused_access_node(&self) -> Option<usize> {
        let focused = self.window.focused?;
        let nodes = &self.window.frame.access;
        let has_focus = |node: &AccessNode| node.focus == Some(focused);
        // The focus may be kept by a box around the field.
        nodes
            .iter()
            .position(|node| has_focus(node) && node.takes_focus)
            .or_else(|| {
                nodes
                    .iter()
                    .position(|node| has_focus(node) && node.role == Role::TextField)
            })
            .or_else(|| nodes.iter().position(has_focus))
    }

    /// Clicks an element for assistive technology.
    pub(crate) fn press_access_node(&mut self, index: usize) {
        let Some(node) = self.window.frame.access.get(index) else {
            return;
        };
        let center = node.bounds.center();
        self.mouse_move(center, Modifiers::default());
        self.mouse_down(MouseButton::Left, center, Modifiers::default());
        self.mouse_up(MouseButton::Left, center, Modifiers::default());
    }

    /// Focuses an element for assistive technology.
    pub(crate) fn focus_access_node(&mut self, index: usize) {
        if let Some(focus) = self.window.frame.access.get(index).and_then(|node| node.focus) {
            self.focus(&FocusHandle(focus));
        }
    }

    /// Whether something in the path of the focused element handles the action.
    pub fn is_action_available(&self, action: Action) -> bool {
        let path = self.window.frame.key_path(self.window.focused);
        path.iter().any(|index| {
            self.window.frame.keys[*index]
                .actions
                .iter()
                .any(|(name, _)| *name == action)
        }) || self.global_actions.contains_key(&action)
    }

    /// Runs an action on the focused element or its closest parent that handles it; returns whether one did.
    pub fn dispatch(&mut self, action: Action) -> bool {
        let path = self.window.frame.key_path(self.window.focused);
        for index in path {
            let listeners: Vec<_> = self.window.frame.keys[index]
                .actions
                .iter()
                .filter(|(name, _)| *name == action)
                .map(|(_, listener)| Rc::clone(listener))
                .collect();
            for listener in listeners {
                self.window.propagate = false;
                listener(self);
                if !self.window.propagate {
                    return true;
                }
            }
        }
        if let Some(listener) = self.global_actions.get(&action).map(Rc::clone) {
            listener(self);
            return true;
        }
        false
    }

    /// Handles a press of a mouse button.
    pub fn mouse_down(&mut self, button: MouseButton, position: Point, modifiers: Modifiers) {
        let now = self.now();
        self.window.mouse = Some(position);
        self.window.modifiers = modifiers;
        self.window.focus_visible = false;
        self.window.tooltip.dismiss();
        self.refresh();
        let repeated = self.window.last_press.filter(|press| {
            press.button == button
                && now.duration_since(press.time) < DOUBLE_CLICK_TIME
                && press.position.distance(position) < DOUBLE_CLICK_DISTANCE
        });
        let count = repeated.map_or(1, |press| press.count + 1);
        self.window.last_press = Some(Press {
            time: now,
            position,
            button,
            count,
        });

        // A click outside of an open menu only closes the menu, as native menus do.
        let mut dismissed = false;
        for overlay in self.window.frame.overlays.clone().into_iter().rev() {
            if overlay.bounds.contains(position) {
                break;
            }
            if let Some(on_dismiss) = overlay.on_dismiss {
                on_dismiss(self);
                dismissed = true;
            }
        }
        if dismissed {
            self.flush();
            return;
        }

        let hits = self.window.frame.hit_test(position);
        let focus = hits.iter().find_map(|id| {
            let item = self.window.frame.focusables.iter().find(|item| item.id == *id)?;
            item.on_click.then_some(item.focus)
        });
        if focus.is_some() {
            self.window.focused = focus;
        }
        self.window.pressed.clone_from(&hits);
        self.window.propagate = true;
        let mut handled = false;
        // A button in an area that can be dragged is pressed without dragging the area.
        let mut on_button = false;
        for id in &hits {
            let Some(listeners) = self.window.frame.listeners.get(id).map(Rc::clone) else {
                continue;
            };
            let bounds = self.bounds_of(*id);
            let event = MouseEvent {
                position,
                button,
                modifiers,
                click_count: count,
                bounds,
            };
            for listener in &listeners.mouse_down {
                handled = true;
                listener(&event, self);
            }
            if !self.window.propagate {
                break;
            }
            handled |= !listeners.click.is_empty();
            let drags = match button {
                MouseButton::Left => &listeners.drag,
                MouseButton::Right => &listeners.right_drag,
                MouseButton::Middle => &Vec::new(),
            };
            // A second button does not take over a drag that is going on.
            let is_free = self.window.capture.is_none_or(|capture| capture.button == button);
            if !drags.is_empty() && !on_button && is_free {
                handled = true;
                let starts_now = button == MouseButton::Left;
                self.window.capture = Some(Capture {
                    id: *id,
                    button,
                    has_started: starts_now,
                    bounds,
                    start: position,
                    last: position,
                    click_count: count,
                });
                if starts_now {
                    self.drag(DragPhase::Start, position);
                }
                break;
            }
            on_button |= !listeners.click.is_empty();
        }
        let on_title = |cx: &Self| {
            hits.iter()
                .any(|id| cx.window.frame.hitbox(*id).is_some_and(|hitbox| hitbox.moves_window))
        };
        if !handled && button == MouseButton::Left && on_title(self) {
            self.request(if count == 2 {
                PlatformRequest::ToggleMaximize
            } else {
                PlatformRequest::MoveWindow
            });
        }
        self.flush();
    }

    fn bounds_of(&self, id: GlobalId) -> Rect {
        self.window
            .frame
            .hitbox(id)
            .map_or_else(Rect::default, |hitbox| hitbox.bounds)
    }

    fn drag(&mut self, phase: DragPhase, position: Point) {
        let Some(capture) = self.window.capture else { return };
        // The element may have moved since the press; when it is gone the last known place is used.
        let bounds = self
            .window
            .frame
            .hitbox(capture.id)
            .map_or(capture.bounds, |hitbox| hitbox.bounds);
        let event = DragEvent {
            phase,
            start: capture.start,
            position,
            delta: Point::new(position.x - capture.last.x, position.y - capture.last.y),
            modifiers: self.window.modifiers,
            click_count: capture.click_count,
            bounds,
        };
        self.window.capture = Some(Capture {
            last: position,
            bounds,
            has_started: true,
            ..capture
        });
        if let Some(listeners) = self.window.frame.listeners.get(&capture.id).map(Rc::clone) {
            let drags = match capture.button {
                MouseButton::Right => &listeners.right_drag,
                _ => &listeners.drag,
            };
            for listener in drags {
                listener(&event, self);
            }
        }
    }

    /// Handles movement of the mouse.
    pub fn mouse_move(&mut self, position: Point, modifiers: Modifiers) {
        self.window.mouse = Some(position);
        self.window.modifiers = modifiers;
        if let Some(capture) = self.window.capture {
            if capture.has_started {
                self.drag(DragPhase::Move, position);
            } else if capture.start.distance(position) > DRAG_START {
                self.drag(DragPhase::Start, position);
            }
            self.refresh();
            self.flush();
            return;
        }
        let hits = self.window.frame.hit_test(position);
        if hits != self.window.hovered {
            let old = std::mem::replace(&mut self.window.hovered, hits.clone());
            for (ids, others, inside) in [(&old, &hits, false), (&hits, &old, true)] {
                for id in ids.iter().filter(|id| !others.contains(id)) {
                    if let Some(listeners) = self.window.frame.listeners.get(id).map(Rc::clone) {
                        for listener in &listeners.hover {
                            listener(inside, self);
                        }
                    }
                }
            }
            self.refresh();
        }
        self.window.propagate = true;
        let button = self.window.last_press.map_or(MouseButton::Left, |press| press.button);
        for id in hits {
            let Some(listeners) = self.window.frame.listeners.get(&id).map(Rc::clone) else {
                continue;
            };
            let event = MouseEvent {
                position,
                button,
                modifiers,
                click_count: 0,
                bounds: self.bounds_of(id),
            };
            for listener in &listeners.mouse_move {
                listener(&event, self);
            }
            if !self.window.propagate {
                break;
            }
        }
        self.flush();
    }

    /// Handles the mouse leaving the window.
    pub fn mouse_leave(&mut self) {
        if self.window.capture.is_none() {
            self.window.mouse = None;
            self.window.hovered.clear();
            self.refresh();
        }
    }

    /// Handles the release of a mouse button.
    pub fn mouse_up(&mut self, button: MouseButton, position: Point, modifiers: Modifiers) {
        self.window.mouse = Some(position);
        self.window.modifiers = modifiers;
        self.refresh();
        let mut pressed = std::mem::take(&mut self.window.pressed);
        if let Some(capture) = self.window.capture.filter(|capture| capture.button == button) {
            if capture.has_started {
                self.drag(DragPhase::End, position);
                if button == MouseButton::Right {
                    pressed.clear();
                }
            }
            self.window.capture = None;
        }
        let hits = self.window.frame.hit_test(position);
        let click_count = self.window.last_press.map_or(1, |press| press.count);
        self.window.propagate = true;
        for id in &hits {
            let Some(listeners) = self.window.frame.listeners.get(id).map(Rc::clone) else {
                continue;
            };
            let event = MouseEvent {
                position,
                button,
                modifiers,
                click_count,
                bounds: self.bounds_of(*id),
            };
            for listener in &listeners.mouse_up {
                listener(&event, self);
            }
            if !self.window.propagate {
                break;
            }
        }
        for id in hits.iter().filter(|id| pressed.contains(id)) {
            let Some(listeners) = self.window.frame.listeners.get(id).map(Rc::clone) else {
                continue;
            };
            let clicks = match button {
                MouseButton::Left => &listeners.click,
                MouseButton::Right => &listeners.right_click,
                MouseButton::Middle => &listeners.middle_click,
            };
            if clicks.is_empty() {
                continue;
            }
            let event = ClickEvent {
                position,
                modifiers,
                click_count,
                bounds: self.bounds_of(*id),
            };
            self.window.propagate = false;
            for listener in clicks {
                listener(&event, self);
            }
            if !self.window.propagate {
                break;
            }
        }
        self.flush();
    }

    /// Handles wheel or trackpad scrolling.
    pub fn scroll(&mut self, delta: Point, position: Point, precise: bool, modifiers: Modifiers) {
        self.window.mouse = Some(position);
        self.window.modifiers = modifiers;
        self.window.propagate = true;
        let delta = if modifiers.shift && !precise {
            Point::new(delta.y, delta.x)
        } else {
            delta
        };
        for id in self.window.frame.hit_test(position) {
            let bounds = self.bounds_of(id);
            if let Some(listeners) = self.window.frame.listeners.get(&id).map(Rc::clone)
                && !listeners.scroll.is_empty()
            {
                let event = ScrollEvent {
                    position,
                    delta,
                    modifiers,
                    precise,
                    bounds,
                };
                self.window.propagate = false;
                for listener in &listeners.scroll {
                    listener(&event, self);
                }
                if !self.window.propagate {
                    break;
                }
            }
            let handle: Option<ScrollHandle> = self.window.frame.hitbox(id).and_then(|hitbox| hitbox.scroll.clone());
            if let Some(handle) = handle
                && handle.scroll_by(Point::new(-delta.x, -delta.y))
            {
                self.refresh();
                break;
            }
        }
        self.flush();
    }

    /// Whether something under the mouse would react to scrolling.
    #[cfg(target_family = "wasm")]
    pub(crate) fn takes_scroll(&self) -> bool {
        let Some(position) = self.window.mouse else {
            return false;
        };
        let frame = &self.window.frame;
        frame.hit_test(position).into_iter().any(|id| {
            let listens = frame.listeners.get(&id).is_some_and(|it| !it.scroll.is_empty());
            let handle = frame.hitbox(id).and_then(|hitbox| hitbox.scroll.as_ref());
            listens || handle.is_some_and(|handle| handle.max_offset() != Point::default())
        })
    }

    /// Handles a magnification gesture.
    pub fn pinch(&mut self, delta: f32, position: Point) {
        for id in self.window.frame.hit_test(position) {
            let Some(listeners) = self.window.frame.listeners.get(&id).map(Rc::clone) else {
                continue;
            };
            if listeners.pinch.is_empty() {
                continue;
            }
            let event = PinchEvent {
                position,
                delta,
                bounds: self.bounds_of(id),
            };
            for listener in &listeners.pinch {
                listener(&event, self);
            }
            break;
        }
        self.flush();
    }

    /// Handles a change of the held modifier keys.
    pub fn modifiers_changed(&mut self, modifiers: Modifiers) {
        if self.window.modifiers != modifiers {
            self.window.modifiers = modifiers;
            self.refresh();
        }
    }

    /// Handles a key press; returns whether something reacted to it.
    pub fn key_down(&mut self, event: &KeyEvent) -> bool {
        self.window.modifiers = event.modifiers;
        self.window.tooltip.dismiss();
        if !self.is_key_held(&event.key) {
            self.window.held_keys.push(event.key.clone());
        }
        let handled = self.handle_key(event);
        self.flush();
        handled
    }

    /// Handles the release of a key.
    pub fn key_up(&mut self, key: &str) {
        let before = self.window.held_keys.len();
        self.window.held_keys.retain(|held| held != key);
        if self.window.held_keys.len() != before {
            self.refresh();
        }
    }

    /// Whether a key is held down, such as the space bar while the canvas is moved.
    pub fn is_key_held(&self, key: &str) -> bool {
        self.window.held_keys.iter().any(|held| held == key)
    }

    fn handle_key(&mut self, event: &KeyEvent) -> bool {
        let shortcut = event.modifiers.command || event.modifiers.control;
        if event.key == "escape" {
            let top = self.window.frame.overlays.iter().rev();
            let dismiss = top.clone().find_map(|overlay| overlay.on_dismiss.clone());
            if let Some(on_dismiss) = dismiss {
                on_dismiss(self);
                self.refresh();
                return true;
            }
        }
        self.window.propagate = true;
        let path = self.window.frame.key_path(self.window.focused);
        for index in path {
            for listener in self.window.frame.keys[index].captured_keys.clone() {
                listener(event, self);
            }
            if !self.window.propagate {
                return true;
            }
        }

        // While text is being typed, characters are never shortcuts.
        // Characters typed with Alt may be, as `ą` has to stay a letter while `shift-alt-f` can be bound.
        let is_bound = |cx: &Self| {
            let contexts = cx.window.frame.contexts(&cx.window.frame.key_path(cx.window.focused));
            event.modifiers.alt && cx.keymap.find(&[Keystroke::from_event(event)], &contexts) != Match::None
        };
        let typing = self.window.frame.input.is_some()
            && !shortcut
            && !self.is_in_sequence()
            && !is_bound(self)
            && event
                .text
                .as_ref()
                .is_some_and(|text| !text.chars().any(char::is_control));
        if !typing && self.handle_shortcut(event) {
            return true;
        }

        self.window.propagate = true;
        let path = self.window.frame.key_path(self.window.focused);
        for index in path {
            for listener in self.window.frame.keys[index].keys.clone() {
                listener(event, self);
            }
            if !self.window.propagate {
                return true;
            }
        }

        let focused = self
            .window
            .frame
            .focusables
            .iter()
            .find(|item| Some(item.focus) == self.window.focused)
            .cloned();
        if matches!(event.key.as_str(), "enter" | "space")
            && event.modifiers.is_empty()
            && let Some(item) = focused
            && let Some(listeners) = self.window.frame.listeners.get(&item.id).map(Rc::clone)
            && !listeners.click.is_empty()
        {
            let click = ClickEvent {
                position: item.bounds.center(),
                modifiers: event.modifiers,
                click_count: 1,
                bounds: item.bounds,
            };
            for listener in &listeners.click {
                listener(&click, self);
            }
            return true;
        }
        if event.key == "tab" && !shortcut && !event.modifiers.alt {
            return self.focus_next(event.modifiers.shift);
        }
        if typing
            && let Some(text) = &event.text
            && let Some(input) = self.window.frame.input.clone()
        {
            (input.on_text)(TextInput::Commit(text.clone()), self);
            return true;
        }
        false
    }

    /// Whether the keys pressed just now are the beginning of a longer shortcut.
    fn is_in_sequence(&self) -> bool {
        let is_recent = |since| self.now().duration_since(since) <= SEQUENCE_TIMEOUT;
        !self.window.pending_keys.is_empty() && self.window.pending_since.is_some_and(is_recent)
    }

    fn handle_shortcut(&mut self, event: &KeyEvent) -> bool {
        let now = self.now();
        if !self.is_in_sequence() {
            self.window.pending_keys.clear();
        }
        let path = self.window.frame.key_path(self.window.focused);
        let contexts = self.window.frame.contexts(&path);
        self.window.pending_keys.push(Keystroke::from_event(event));
        let mut result = self.keymap.find(&self.window.pending_keys, &contexts);
        if result == Match::None && self.window.pending_keys.len() > 1 {
            // The sequence does not exist, so the last key starts over.
            self.window.pending_keys.drain(..self.window.pending_keys.len() - 1);
            result = self.keymap.find(&self.window.pending_keys, &contexts);
        }
        match result {
            Match::Prefix => {
                self.window.pending_since = Some(now);
                true
            }
            Match::Actions(actions) => {
                self.window.pending_keys.clear();
                self.window.pending_since = None;
                actions.into_iter().any(|action| self.dispatch(action))
            }
            Match::None => {
                self.window.pending_keys.clear();
                self.window.pending_since = None;
                false
            }
        }
    }

    /// Moves focus to the next or previous element reachable with the Tab key.
    pub fn focus_next(&mut self, backwards: bool) -> bool {
        let frame = &self.window.frame;
        let modal = frame.overlays.iter().rev().find(|overlay| overlay.modal);
        let layer = modal.map_or(0, |overlay| overlay.layer);
        let items: Vec<_> = frame
            .focusables
            .iter()
            .filter(|item| item.on_tab && item.layer >= layer)
            .collect();
        let current = items.iter().position(|item| Some(item.focus) == self.window.focused);
        let next = match (current, backwards) {
            (Some(index), false) => index + 1,
            (Some(index), true) => index + items.len() - 1,
            (None, false) => 0,
            (None, true) => items.len().saturating_sub(1),
        };
        let Some(item) = items.get(next % items.len().max(1)) else {
            return false;
        };
        self.window.focused = Some(item.focus);
        self.window.focus_visible = true;
        self.refresh();
        true
    }

    /// Handles text from an input method.
    pub fn text_input(&mut self, input: TextInput) {
        if let Some(target) = self.window.frame.input.clone() {
            (target.on_text)(input, self);
            self.refresh();
        }
        self.flush();
    }

    /// Handles a new window size.
    pub fn resize(&mut self, size: Size, scale: ScaleFactor) {
        self.window.size = size;
        self.window.scale = scale;
        self.refresh();
    }

    /// Handles the window being maximized or restored.
    pub fn set_window_maximized(&mut self, maximized: bool) {
        if self.window.maximized != maximized {
            self.window.maximized = maximized;
            self.refresh();
        }
    }

    /// Handles the window coming to the front or going to the back.
    pub fn set_window_active(&mut self, active: bool) {
        self.window.active = active;
        self.window.modifiers = Modifiers::default();
        // The release of keys happens unseen while another window has them.
        self.window.held_keys.clear();
        self.refresh();
    }
}
