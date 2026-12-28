use std::rc::Rc;

use taffy::{AvailableSpace, NodeId, TaffyTree};
use wui_scene::{Point, Rect, Size};
use wui_text::{FontSpan, TextStyle, TextSystem, Wrap};

use crate::SharedString;

/// Text whose size depends on the space it gets.
#[derive(Debug, Clone)]
pub(crate) struct MeasuredText {
    pub(crate) content: SharedString,
    pub(crate) style: TextStyle,
    pub(crate) spans: Rc<[FontSpan]>,
    pub(crate) wrap: Wrap,
}

/// Flexbox and grid layout of one frame.
#[derive(Debug)]
pub(crate) struct LayoutEngine {
    tree: TaffyTree<MeasuredText>,
}

impl LayoutEngine {
    pub(crate) fn new() -> Self {
        let mut tree = TaffyTree::new();
        // Positions are snapped to physical pixels when painting, which also works at fractional scales.
        tree.disable_rounding();
        Self { tree }
    }

    pub(crate) fn clear(&mut self) {
        self.tree.clear();
    }

    pub(crate) fn node(&mut self, mut style: taffy::Style, children: &[NodeId]) -> NodeId {
        if style.position == taffy::Position::Static {
            // Every element is the reference for absolutely positioned children.
            style.position = taffy::Position::Relative;
        }
        self.tree.new_with_children(style, children).unwrap_or_else(|error| {
            tracing::error!(%error, "layout node could not be created");
            NodeId::from(0_u64)
        })
    }

    pub(crate) fn text(&mut self, style: taffy::Style, text: MeasuredText) -> NodeId {
        self.tree.new_leaf_with_context(style, text).unwrap_or_else(|error| {
            tracing::error!(%error, "layout node could not be created");
            NodeId::from(0_u64)
        })
    }

    pub(crate) fn compute(
        &mut self,
        root: NodeId,
        width: AvailableSpace,
        height: AvailableSpace,
        text_system: &mut TextSystem,
    ) {
        let available = taffy::Size { width, height };
        let result = self
            .tree
            .compute_layout_with_measure(root, available, |inputs, _, text, style| {
                taffy::compute_leaf_layout(
                    inputs,
                    style,
                    |_, _| 0.0,
                    |known, available| {
                        let Some(text) = text else {
                            return taffy::Size::ZERO;
                        };
                        let size = measure(text, known.width, available.width, text_system);
                        taffy::Size {
                            width: known.width.unwrap_or(size.width),
                            height: known.height.unwrap_or(size.height),
                        }
                    },
                )
            });
        if let Err(error) = result {
            tracing::error!(%error, "layout failed");
        }
    }

    /// Bounds relative to the parent.
    pub(crate) fn bounds(&self, node: NodeId) -> Rect {
        self.tree.layout(node).map_or_else(
            |_| Rect::default(),
            |layout| {
                Rect::new(
                    layout.location.x,
                    layout.location.y,
                    layout.size.width,
                    layout.size.height,
                )
            },
        )
    }

    /// Size of everything inside a node, including padding.
    pub(crate) fn content_size(&self, node: NodeId) -> Size {
        self.tree.layout(node).map_or_else(
            |_| Size::default(),
            |layout| {
                let overflow = layout.scrollable_overflow_rect.rect();
                Size::new(overflow.right, overflow.bottom)
            },
        )
    }
}

fn measure(text: &MeasuredText, known: Option<f32>, available: AvailableSpace, system: &mut TextSystem) -> Size {
    let width = match (known, available) {
        (Some(width), _) | (None, AvailableSpace::Definite(width)) => Some(width),
        (None, AvailableSpace::MaxContent) => None,
        (None, AvailableSpace::MinContent) => match text.wrap {
            Wrap::Words => Some(longest_word(text, system)),
            Wrap::Ellipsis => Some(0.0),
            Wrap::None => None,
        },
    };
    let size = system
        .layout(&text.content, &text.style, &text.spans, width, text.wrap)
        .size();
    Size::new(size.width.ceil(), size.height)
}

fn longest_word(text: &MeasuredText, system: &mut TextSystem) -> f32 {
    text.content
        .split_whitespace()
        .map(|word| system.shape(word, &text.style, &[]).width())
        .fold(0.0, f32::max)
        .ceil()
}

/// Moves the edges of a rectangle to physical pixels.
pub(crate) fn snap(rect: Rect, scale: wui_scene::ScaleFactor) -> Rect {
    let origin = Point::new(scale.snap(rect.x), scale.snap(rect.y));
    Rect::new(
        origin.x,
        origin.y,
        scale.snap(rect.right()) - origin.x,
        scale.snap(rect.bottom()) - origin.y,
    )
}
