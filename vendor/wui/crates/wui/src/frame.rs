use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use wui_scene::{Point, Rect};

use crate::SharedString;
use crate::app::App;
use crate::div::Listeners;
use crate::element::GlobalId;
use crate::event::{CursorStyle, KeyEvent, TextInput};
use crate::keymap::Action;
use crate::scroll::ScrollHandle;
use crate::window::FocusId;

/// What an element is, for assistive technology and for tests that look for elements by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Role {
    /// Something that can be pressed.
    Button,
    /// A box that can be checked.
    Checkbox,
    /// A switch that is on or off.
    Switch,
    /// Editable text.
    TextField,
    /// One of several pages.
    Tab,
    /// Entries below each other.
    List,
    /// An entry of a list.
    ListItem,
    /// An entry of a tree.
    TreeItem,
    /// An entry of a menu.
    MenuItem,
    /// An area with things that belong together.
    Group,
    /// A window inside the window.
    Dialog,
    /// Text that names or explains something.
    Label,
    /// Plain text in the window; added by itself, and not found by name in tests.
    Text,
    /// A message about something that has just happened, read out at once.
    Status,
    /// A picture or drawing.
    Image,
    /// A bar between two panes.
    Splitter,
    /// A value to set by dragging.
    Slider,
}

/// An element as assistive technology sees it.
#[derive(Debug, Clone)]
pub struct AccessNode {
    /// Identity of the element.
    pub id: GlobalId,
    /// What it is.
    pub role: Role,
    /// Its name.
    pub label: SharedString,
    /// Position in the window.
    pub bounds: Rect,
    /// Whether it reacts to input.
    pub enabled: bool,
    /// State of checkboxes, switches and selectable items.
    pub checked: Option<bool>,
    /// What a field contains.
    pub value: Option<SharedString>,
    /// Index of the element that contains it.
    pub parent: Option<usize>,
    /// The focus it takes, or that of the closest element around it.
    pub(crate) focus: Option<FocusId>,
    pub(crate) takes_focus: bool,
    pub(crate) is_clickable: bool,
}

/// Area that reacts to the mouse.
#[derive(Debug, Clone)]
pub(crate) struct Hitbox {
    pub(crate) id: GlobalId,
    /// Full bounds, reported in events.
    pub(crate) bounds: Rect,
    /// The part that is not cut off by parents.
    pub(crate) visible: Rect,
    /// Whether elements below are unreachable.
    pub(crate) occlude: bool,
    pub(crate) cursor: Option<CursorStyle>,
    pub(crate) scroll: Option<ScrollHandle>,
    pub(crate) moves_window: bool,
}

pub(crate) type KeyListener = Rc<dyn Fn(&KeyEvent, &mut App)>;
pub(crate) type ActionListener = Rc<dyn Fn(&mut App)>;

/// A step on the way from the focused element to the root, for keyboard events.
#[derive(Clone, Default)]
pub(crate) struct KeyNode {
    pub(crate) parent: Option<usize>,
    pub(crate) context: Option<&'static str>,
    pub(crate) keys: Vec<KeyListener>,
    pub(crate) captured_keys: Vec<KeyListener>,
    pub(crate) actions: Vec<(Action, ActionListener)>,
}

#[derive(Debug, Clone)]
pub(crate) struct Focusable {
    pub(crate) focus: FocusId,
    pub(crate) id: GlobalId,
    pub(crate) node: usize,
    pub(crate) bounds: Rect,
    pub(crate) on_click: bool,
    pub(crate) on_tab: bool,
    /// Which overlay contains it; 0 is the window itself.
    pub(crate) layer: usize,
}

#[derive(Clone)]
pub(crate) struct OverlayRecord {
    pub(crate) bounds: Rect,
    pub(crate) on_dismiss: Option<ActionListener>,
    /// Whether keyboard focus stays inside.
    pub(crate) modal: bool,
    pub(crate) layer: usize,
}

/// Where typed text goes.
#[derive(Clone)]
pub(crate) struct InputTarget {
    pub(crate) on_text: Rc<dyn Fn(TextInput, &mut App)>,
    pub(crate) caret: Rect,
}

/// Everything a painted frame knows about input.
#[derive(Clone, Default)]
pub(crate) struct Frame {
    pub(crate) hitboxes: Vec<Hitbox>,
    pub(crate) listeners: HashMap<GlobalId, Rc<Listeners>>,
    pub(crate) keys: Vec<KeyNode>,
    pub(crate) focusables: Vec<Focusable>,
    pub(crate) access: Vec<AccessNode>,
    pub(crate) overlays: Vec<OverlayRecord>,
    pub(crate) input: Option<InputTarget>,
}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("hitboxes", &self.hitboxes.len())
            .field("focusables", &self.focusables)
            .finish_non_exhaustive()
    }
}

impl Frame {
    /// Elements under a point, topmost first.
    pub(crate) fn hit_test(&self, position: Point) -> Vec<GlobalId> {
        let mut hits = Vec::new();
        for hitbox in self.hitboxes.iter().rev() {
            if hitbox.visible.contains(position) {
                hits.push(hitbox.id);
                if hitbox.occlude {
                    break;
                }
            }
        }
        hits
    }

    pub(crate) fn hitbox(&self, id: GlobalId) -> Option<&Hitbox> {
        self.hitboxes.iter().rev().find(|hitbox| hitbox.id == id)
    }

    /// Keyboard nodes from the focused element to the root.
    pub(crate) fn key_path(&self, focused: Option<FocusId>) -> Vec<usize> {
        let start = focused
            .and_then(|focus| self.focusables.iter().find(|item| item.focus == focus))
            .map_or(0, |item| item.node);
        let mut path = Vec::new();
        let mut current = (start < self.keys.len()).then_some(start);
        while let Some(index) = current {
            path.push(index);
            current = self.keys[index].parent;
        }
        path
    }

    pub(crate) fn contexts(&self, path: &[usize]) -> Vec<&'static str> {
        path.iter()
            .rev()
            .filter_map(|index| self.keys[*index].context)
            .collect()
    }
}
