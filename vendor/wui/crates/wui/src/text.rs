use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use taffy::NodeId;
use wui_scene::{Color, ImageData, ImageDraw, Outline, Point, Primitive, Rect};
use wui_text::FontSpan;

use crate::SharedString;
use crate::app::App;
use crate::element::{AnyElement, Element, IntoElement};
use crate::frame::{AccessNode, Role};
use crate::layout::MeasuredText;
use crate::style::ResolvedText;

/// Time an icon takes to turn.
const TURN: Duration = Duration::from_millis(140);

/// A piece of text. Looks come from the element around it.
#[derive(Debug, Clone)]
pub struct Text {
    content: SharedString,
    spans: Rc<[FontSpan]>,
    colors: Vec<(Range<usize>, Color)>,
    backgrounds: Vec<(Range<usize>, Color)>,
    resolved: Option<ResolvedText>,
}

/// Creates a piece of text.
pub fn text(content: impl Into<SharedString>) -> Text {
    Text {
        content: content.into(),
        spans: Rc::from([]),
        colors: Vec::new(),
        backgrounds: Vec::new(),
        resolved: None,
    }
}

impl Text {
    /// Colors parts of the text; ranges are sorted and do not overlap.
    #[must_use]
    pub fn colors(mut self, colors: Vec<(Range<usize>, Color)>) -> Self {
        self.colors = colors;
        self
    }

    /// Puts a color behind parts of the text.
    #[must_use]
    pub fn backgrounds(mut self, backgrounds: Vec<(Range<usize>, Color)>) -> Self {
        self.backgrounds = backgrounds;
        self
    }

    /// Changes weight and slant of parts of the text.
    #[must_use]
    pub fn spans(mut self, spans: Vec<FontSpan>) -> Self {
        self.spans = spans.into();
        self
    }
}

impl Text {
    /// Lets assistive technology read the text, unless the element around it says the same.
    fn describe(&self, bounds: Rect, cx: &mut App) {
        let parent = cx.window.access_parent;
        let around = parent.map(|parent| &cx.window.next.access[parent]);
        let is_named = around.is_some_and(|around| match around.role {
            Role::Dialog | Role::Group | Role::List => false,
            Role::ListItem | Role::TreeItem => around.label == self.content,
            _ => true,
        });
        if is_named || self.content.trim().is_empty() {
            return;
        }
        let id = cx.window.current_id;
        cx.window.next.access.push(AccessNode {
            id,
            role: Role::Text,
            label: Arc::clone(&self.content),
            bounds,
            enabled: true,
            checked: None,
            value: None,
            parent,
            focus: None,
            takes_focus: false,
            is_clickable: false,
        });
    }
}

impl Element for Text {
    fn layout(&mut self, cx: &mut App) -> NodeId {
        let resolved = cx.window.text.clone();
        let measured = MeasuredText {
            content: Arc::clone(&self.content),
            style: resolved.style.clone(),
            spans: Rc::clone(&self.spans),
            wrap: resolved.wrap,
        };
        self.resolved = Some(resolved);
        cx.window.layout.text(taffy::Style::default(), measured)
    }

    fn prepaint(&mut self, _bounds: Rect, _cx: &mut App) {}

    fn paint(&mut self, bounds: Rect, cx: &mut App) {
        let Some(resolved) = &self.resolved else { return };
        let paragraph = cx.text.layout(
            &self.content,
            &resolved.style,
            &self.spans,
            Some(bounds.width),
            resolved.wrap,
        );
        self.describe(bounds, cx);
        let color = cx.window.color;
        for (range, color) in &self.backgrounds {
            for rect in paragraph.selection(range.clone()) {
                cx.window.scene.fill(rect.translate(bounds.origin()), *color, 2.0);
            }
        }
        paragraph.paint(
            &mut cx.window.scene,
            bounds.origin(),
            (bounds.width, resolved.align),
            color,
            &self.colors,
        );
    }
}

impl IntoElement for Text {
    fn into_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}

impl IntoElement for &'static str {
    fn into_element(self) -> AnyElement {
        text(self).into_element()
    }
}

impl IntoElement for String {
    fn into_element(self) -> AnyElement {
        text(self).into_element()
    }
}

impl IntoElement for SharedString {
    fn into_element(self) -> AnyElement {
        text(self).into_element()
    }
}

/// A single-color drawing in the color of the text around it.
#[derive(Debug, Clone)]
pub struct Icon {
    outline: Arc<Outline>,
    view: f32,
    size: f32,
    color: Option<Color>,
    /// Pictures of a movement, and whether the last one is wanted instead of the first.
    turn: Option<(&'static [Arc<Outline>], bool)>,
}

/// Creates an icon from an outline drawn on a square of `view` units, shown at `size` pixels.
pub fn icon(outline: &Arc<Outline>, view: f32, size: f32) -> Icon {
    Icon {
        outline: Arc::clone(outline),
        view,
        size,
        color: None,
        turn: None,
    }
}

/// Creates an icon that moves through several pictures when `is_turned` changes, such as an arrow that turns.
/// Returns `None` when there are no pictures.
pub fn turning_icon(steps: &'static [Arc<Outline>], view: f32, size: f32, is_turned: bool) -> Option<Icon> {
    let last = if is_turned { steps.last() } else { steps.first() }?;
    Some(Icon {
        turn: Some((steps, is_turned)),
        ..icon(last, view, size)
    })
}

impl Icon {
    /// Uses a color other than that of the text.
    #[must_use]
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

impl Element for Icon {
    fn layout(&mut self, cx: &mut App) -> NodeId {
        let style = taffy::Style {
            size: taffy::Size::length(self.size),
            flex_shrink: 0.0,
            ..taffy::Style::default()
        };
        cx.window.layout.node(style, &[])
    }

    fn prepaint(&mut self, _bounds: Rect, _cx: &mut App) {}

    fn paint(&mut self, bounds: Rect, cx: &mut App) {
        let color = self.color.unwrap_or(cx.window.color);
        if let Some((steps, is_turned)) = self.turn {
            let turned = cx.moving(cx.window.current_id, f32::from(u8::from(is_turned)), TURN);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a small number of pictures"
            )]
            let step = (turned * (steps.len() - 1) as f32).round() as usize;
            self.outline = Arc::clone(&steps[step.min(steps.len() - 1)]);
        }
        cx.window
            .scene
            .shape(&self.outline, bounds.origin(), bounds.width / self.view, color);
    }
}

impl IntoElement for Icon {
    fn into_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}

/// A picture scaled to fit its box.
#[derive(Debug, Clone)]
pub struct Picture {
    image: Arc<ImageData>,
    size: wui_scene::Size,
    radius: f32,
}

/// Creates a picture with a size in logical pixels.
pub fn picture(image: &Arc<ImageData>, width: f32, height: f32) -> Picture {
    Picture {
        image: Arc::clone(image),
        size: wui_scene::Size::new(width, height),
        radius: 0.0,
    }
}

impl Picture {
    /// Rounds the corners.
    #[must_use]
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }
}

impl Element for Picture {
    fn layout(&mut self, cx: &mut App) -> NodeId {
        let style = taffy::Style {
            size: taffy::Size {
                width: taffy::Dimension::length(self.size.width),
                height: taffy::Dimension::length(self.size.height),
            },
            ..taffy::Style::default()
        };
        cx.window.layout.node(style, &[])
    }

    fn prepaint(&mut self, _bounds: Rect, _cx: &mut App) {}

    #[expect(clippy::cast_precision_loss, reason = "picture sizes are small")]
    fn paint(&mut self, bounds: Rect, cx: &mut App) {
        let (width, height) = (self.image.width() as f32, self.image.height() as f32);
        let scale = (bounds.width / width).min(bounds.height / height);
        let size = wui_scene::Size::new(width * scale, height * scale);
        let origin = Point::new(
            bounds.x + (bounds.width - size.width) * 0.5,
            bounds.y + (bounds.height - size.height) * 0.5,
        );
        cx.window.scene.push(Primitive::Image(ImageDraw {
            image: Arc::clone(&self.image),
            rect: Rect::from_origin(origin, size),
            radius: self.radius,
            opacity: 1.0,
        }));
    }
}

impl IntoElement for Picture {
    fn into_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}

type PaintCallback = Box<dyn FnOnce(Rect, &mut App)>;

/// An area painted by a function.
pub struct Canvas {
    layout: taffy::Style,
    paint: Option<PaintCallback>,
}

impl std::fmt::Debug for Canvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Canvas").finish_non_exhaustive()
    }
}

/// Creates an area that fills its parent and is painted by a function receiving its bounds.
pub fn canvas(paint: impl FnOnce(Rect, &mut App) + 'static) -> Canvas {
    Canvas {
        layout: taffy::Style {
            size: taffy::Size::percent(1.0),
            ..taffy::Style::default()
        },
        paint: Some(Box::new(paint)),
    }
}

impl Element for Canvas {
    fn layout(&mut self, cx: &mut App) -> NodeId {
        cx.window.layout.node(self.layout.clone(), &[])
    }

    fn prepaint(&mut self, _bounds: Rect, _cx: &mut App) {}

    fn paint(&mut self, bounds: Rect, cx: &mut App) {
        if let Some(paint) = self.paint.take() {
            paint(bounds, cx);
        }
    }
}

impl IntoElement for Canvas {
    fn into_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}
