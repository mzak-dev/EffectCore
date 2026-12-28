use std::hash::{DefaultHasher, Hash, Hasher};

use taffy::{AvailableSpace, NodeId};
use wui_scene::{Point, Rect, Size};

use crate::SharedString;
use crate::app::{App, Context};
use crate::entity::Entity;

/// Name of an element among its siblings. Give one to elements that can change place, such as list items.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ElementId {
    /// A fixed name.
    Name(&'static str),
    /// A name with a number.
    Indexed(&'static str, u64),
    /// A name made at run time.
    Text(SharedString),
}

impl From<&'static str> for ElementId {
    fn from(name: &'static str) -> Self {
        Self::Name(name)
    }
}

impl From<(&'static str, usize)> for ElementId {
    fn from((name, index): (&'static str, usize)) -> Self {
        Self::Indexed(name, index as u64)
    }
}

impl From<(&'static str, u64)> for ElementId {
    fn from((name, index): (&'static str, u64)) -> Self {
        Self::Indexed(name, index)
    }
}

impl From<String> for ElementId {
    fn from(name: String) -> Self {
        Self::Text(name.into())
    }
}

impl From<SharedString> for ElementId {
    fn from(name: SharedString) -> Self {
        Self::Text(name)
    }
}

/// Identity of an element across frames: its place in the tree or its [`ElementId`], and that of its parents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct GlobalId(u64);

impl GlobalId {
    pub(crate) fn as_u64(self) -> u64 {
        self.0
    }

    pub(crate) fn child(self, key: &impl Hash) -> Self {
        let mut hasher = DefaultHasher::new();
        (self.0, key).hash(&mut hasher);
        Self(hasher.finish())
    }
}

/// Something that takes part in layout and painting. Lives for one frame.
///
/// The three methods are called once each, in this order, for the whole tree.
pub trait Element: 'static {
    /// Name that identifies the element between frames; by default its position among siblings.
    fn key(&self) -> Option<ElementId> {
        None
    }

    /// Creates the layout node, after those of the children.
    fn layout(&mut self, cx: &mut App) -> NodeId;

    /// Called when positions are known: registers what can be hit by the mouse.
    fn prepaint(&mut self, bounds: Rect, cx: &mut App);

    /// Draws the element.
    fn paint(&mut self, bounds: Rect, cx: &mut App);
}

/// Conversion into an element, so text and views can be used as children directly.
pub trait IntoElement: Sized {
    /// Converts the value.
    fn into_element(self) -> AnyElement;
}

/// Any element together with its place in the frame.
pub struct AnyElement {
    element: Box<dyn Element>,
    id: GlobalId,
    node: Option<NodeId>,
    bounds: Rect,
}

impl std::fmt::Debug for AnyElement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnyElement")
            .field("id", &self.id)
            .field("bounds", &self.bounds)
            .finish_non_exhaustive()
    }
}

impl AnyElement {
    /// Wraps an element.
    pub fn new(element: impl Element) -> Self {
        Self {
            element: Box::new(element),
            id: GlobalId::default(),
            node: None,
            bounds: Rect::default(),
        }
    }

    /// Position in the window, known after [`prepaint`](Self::prepaint).
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Creates the layout node; `index` is the position among siblings.
    pub fn layout(&mut self, index: usize, cx: &mut App) -> NodeId {
        let parent = cx.window.current_id;
        self.id = match self.element.key() {
            Some(key) => parent.child(&key),
            None => parent.child(&index),
        };
        cx.window.current_id = self.id;
        let node = self.element.layout(cx);
        cx.window.current_id = parent;
        self.node = Some(node);
        node
    }

    /// Places the element inside a parent whose content starts at `origin`.
    pub fn prepaint(&mut self, origin: Point, cx: &mut App) {
        let Some(node) = self.node else { return };
        let relative = cx.window.layout.bounds(node);
        let bounds = crate::layout::snap(relative.translate(origin), cx.window.scale);
        self.prepaint_within(bounds, cx);
    }

    /// Places the element at exactly `bounds`.
    pub(crate) fn prepaint_within(&mut self, bounds: Rect, cx: &mut App) {
        let Some(node) = self.node else { return };
        self.bounds = bounds;
        let parent = std::mem::replace(&mut cx.window.current_id, self.id);
        let parent_node = cx.window.current_node.replace(node);
        self.element.prepaint(self.bounds, cx);
        cx.window.current_node = parent_node;
        cx.window.current_id = parent;
    }

    /// Draws the element.
    pub fn paint(&mut self, cx: &mut App) {
        let parent = std::mem::replace(&mut cx.window.current_id, self.id);
        self.element.paint(self.bounds, cx);
        cx.window.current_id = parent;
    }

    /// Lays out an element that is not part of the main tree, such as a list item; returns its size.
    pub fn layout_as_root(&mut self, index: usize, width: Option<f32>, height: Option<f32>, cx: &mut App) -> Size {
        let node = self.layout(index, cx);
        let space = |value: Option<f32>| value.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite);
        cx.compute_layout(node, space(width), space(height));
        cx.window.layout.bounds(node).size()
    }
}

/// A view: state that knows how to show itself.
pub trait Render: Sized + 'static {
    /// Builds the elements for one frame.
    fn render(&mut self, cx: &mut Context<'_, Self>) -> impl IntoElement;
}

struct View<V: Render> {
    entity: Entity<V>,
    content: Option<AnyElement>,
}

impl<V: Render> Element for View<V> {
    fn key(&self) -> Option<ElementId> {
        None
    }

    fn layout(&mut self, cx: &mut App) -> NodeId {
        let mut content = self.entity.update(cx, |view, cx| view.render(cx).into_element());
        // The view has no box of its own; its content takes the place directly.
        let node = content.layout(0, cx);
        self.content = Some(content);
        node
    }

    fn prepaint(&mut self, bounds: Rect, cx: &mut App) {
        if let Some(content) = &mut self.content {
            content.prepaint_within(bounds, cx);
        }
    }

    fn paint(&mut self, _bounds: Rect, cx: &mut App) {
        if let Some(content) = &mut self.content {
            content.paint(cx);
        }
    }
}

impl<V: Render> IntoElement for Entity<V> {
    fn into_element(self) -> AnyElement {
        AnyElement::new(View {
            entity: self,
            content: None,
        })
    }
}

impl IntoElement for AnyElement {
    fn into_element(self) -> AnyElement {
        self
    }
}

/// Elements that contain other elements.
pub trait ParentElement: Sized {
    /// Appends a converted child.
    fn push_child(&mut self, child: AnyElement);

    /// Appends a child.
    fn child(mut self, child: impl IntoElement) -> Self {
        self.push_child(child.into_element());
        self
    }

    /// Appends several children.
    fn children<C: IntoElement>(mut self, children: impl IntoIterator<Item = C>) -> Self {
        for child in children {
            self.push_child(child.into_element());
        }
        self
    }

    /// Changes the element with a function, for styles kept outside.
    fn map<R>(self, change: impl FnOnce(Self) -> R) -> R {
        change(self)
    }

    /// Changes the element only when `condition` holds.
    fn when(self, condition: bool, change: impl FnOnce(Self) -> Self) -> Self {
        if condition { change(self) } else { self }
    }

    /// Changes the element only when there is a value.
    fn when_some<T>(self, value: Option<T>, change: impl FnOnce(Self, T) -> Self) -> Self {
        match value {
            Some(value) => change(self, value),
            None => self,
        }
    }
}
