use std::ops::Range;

use wui_scene::{Point, Rect};

/// Modifier keys held during an event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[expect(clippy::struct_excessive_bools, reason = "one flag per physical key")]
pub struct Modifiers {
    /// Command on macOS, Control elsewhere: the main shortcut key.
    pub command: bool,
    /// Control on macOS, the Windows or Super key elsewhere.
    pub control: bool,
    /// Option or Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
}

impl Modifiers {
    /// Whether no key is held.
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MouseButton {
    /// The primary button.
    Left,
    /// The secondary button.
    Right,
    /// The wheel.
    Middle,
}

/// A press, release or movement of the mouse.
#[derive(Debug, Clone, Copy)]
pub struct MouseEvent {
    /// Position in the window.
    pub position: Point,
    /// The button; the pressed one for movement, or the left one when none is.
    pub button: MouseButton,
    /// Modifier keys.
    pub modifiers: Modifiers,
    /// 1 for a single click, 2 for a double click and so on.
    pub click_count: u32,
    /// Bounds of the element receiving the event.
    pub bounds: Rect,
}

/// Activation of an element by mouse or keyboard.
#[derive(Debug, Clone, Copy)]
pub struct ClickEvent {
    /// Position of the mouse, or the center of the element when activated by keyboard.
    pub position: Point,
    /// Modifier keys.
    pub modifiers: Modifiers,
    /// 1 for a single click, 2 for a double click and so on.
    pub click_count: u32,
    /// Bounds of the element.
    pub bounds: Rect,
}

/// Stage of a drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragPhase {
    /// The button went down on the element.
    Start,
    /// The mouse moved with the button held.
    Move,
    /// The button was released.
    End,
}

/// Movement of the mouse with a button held, delivered to the element where it started.
#[derive(Debug, Clone, Copy)]
pub struct DragEvent {
    /// Stage of the drag.
    pub phase: DragPhase,
    /// Where the button went down.
    pub start: Point,
    /// Current position.
    pub position: Point,
    /// Movement since the previous event.
    pub delta: Point,
    /// Modifier keys.
    pub modifiers: Modifiers,
    /// Clicks of the press that started the drag.
    pub click_count: u32,
    /// Bounds of the element.
    pub bounds: Rect,
}

/// Wheel or trackpad scrolling.
#[derive(Debug, Clone, Copy)]
pub struct ScrollEvent {
    /// Position of the mouse.
    pub position: Point,
    /// Distance in logical pixels; positive values move the content right and down.
    pub delta: Point,
    /// Modifier keys.
    pub modifiers: Modifiers,
    /// Whether the delta comes from a trackpad rather than a wheel with steps.
    pub precise: bool,
    /// Bounds of the element receiving the event.
    pub bounds: Rect,
}

/// Magnification gesture on a trackpad.
#[derive(Debug, Clone, Copy)]
pub struct PinchEvent {
    /// Position of the mouse.
    pub position: Point,
    /// Relative change; 0.1 makes things 10 % larger.
    pub delta: f32,
    /// Bounds of the element receiving the event.
    pub bounds: Rect,
}

/// A key going down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    /// Lowercase character or name of the key, such as `a`, `enter` or `left`.
    pub key: String,
    /// Modifier keys.
    pub modifiers: Modifiers,
    /// Text the key produces, if any.
    pub text: Option<String>,
    /// Whether the key is held and repeating.
    pub repeat: bool,
}

/// Text arriving at the focused text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInput {
    /// Final text to insert.
    Commit(String),
    /// Unfinished text of an input method, replacing the previous unfinished text.
    Preedit {
        /// The text; empty when composition was cancelled.
        text: String,
        /// Selected bytes within the text.
        cursor: Option<Range<usize>>,
    },
}

/// Shape of the mouse cursor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CursorStyle {
    /// The arrow.
    #[default]
    Default,
    /// Hand for links and buttons.
    Pointer,
    /// Vertical bar over text.
    Text,
    /// Cross for drawing.
    Crosshair,
    /// Open hand.
    Grab,
    /// Closed hand.
    Grabbing,
    /// Moving something.
    Move,
    /// Changing a width.
    ResizeHorizontal,
    /// Changing a height.
    ResizeVertical,
    /// Changing width and height towards the bottom right.
    ResizeDiagonal,
    /// Changing width and height towards the bottom left.
    ResizeAntidiagonal,
    /// Not possible here.
    NotAllowed,
}
