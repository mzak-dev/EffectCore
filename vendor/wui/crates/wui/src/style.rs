use taffy::{
    AlignContent, AlignItems, Dimension, Display, FlexDirection, FlexWrap, LengthPercentage, LengthPercentageAuto,
    Overflow, Position,
};
use wui_scene::{Color, Corners, Point};
use wui_text::{FontFamily, TextStyle, Wrap};

/// A shadow below an element, as in CSS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    /// Shadow color.
    pub color: Color,
    /// Distance from the element.
    pub offset: Point,
    /// Blur radius.
    pub blur: f32,
    /// How much larger than the element the shadow is.
    pub spread: f32,
}

/// The part of a style that can change with the state of an element. Unset values keep what was there before.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Visual {
    pub(crate) background: Option<Color>,
    pub(crate) border_color: Option<Color>,
    pub(crate) color: Option<Color>,
    pub(crate) opacity: Option<f32>,
    pub(crate) radii: Option<Corners>,
    pub(crate) shadow: Option<Vec<BoxShadow>>,
    pub(crate) scale: Option<f32>,
    pub(crate) shift: Option<Point>,
}

impl Visual {
    /// Replaces the values that are set in `other`.
    pub(crate) fn refine(&mut self, other: &Self) {
        self.background = other.background.or(self.background);
        self.border_color = other.border_color.or(self.border_color);
        self.color = other.color.or(self.color);
        self.opacity = other.opacity.or(self.opacity);
        self.radii = other.radii.or(self.radii);
        self.scale = other.scale.or(self.scale);
        self.shift = other.shift.or(self.shift);
        if other.shadow.is_some() {
            self.shadow.clone_from(&other.shadow);
        }
    }
}

/// Text properties inherited by everything inside an element.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextProps {
    pub(crate) family: Option<FontFamily>,
    pub(crate) size: Option<f32>,
    pub(crate) weight: Option<u16>,
    pub(crate) italic: Option<bool>,
    pub(crate) line_height: Option<f32>,
    pub(crate) align: Option<f32>,
    pub(crate) wrap: Option<Wrap>,
}

/// Text properties in effect at some point of the tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedText {
    pub(crate) style: TextStyle,
    /// 0 is left, 0.5 centered and 1 right.
    pub(crate) align: f32,
    pub(crate) wrap: Wrap,
}

impl ResolvedText {
    pub(crate) fn refine(&mut self, props: &TextProps) {
        if let Some(family) = &props.family {
            self.style.family = family.clone();
        }
        if let Some(size) = props.size {
            self.style.size = size;
            // Text sizes are set more often than line heights, so a matching one is assumed.
            self.style.line_height = (size * 1.4).round();
        }
        self.style.weight = props.weight.unwrap_or(self.style.weight);
        self.style.italic = props.italic.unwrap_or(self.style.italic);
        self.style.line_height = props.line_height.unwrap_or(self.style.line_height);
        self.align = props.align.unwrap_or(self.align);
        self.wrap = props.wrap.unwrap_or(self.wrap);
    }
}

/// Methods for the visual part of a style. Also usable inside `hover`, `active`, `focus` and similar closures.
pub trait Styled: Sized {
    /// The values the methods change.
    fn visual(&mut self) -> &mut Visual;

    /// Background color.
    fn bg(mut self, color: Color) -> Self {
        self.visual().background = Some(color);
        self
    }

    /// Border color; needs a border width to be visible.
    fn border_color(mut self, color: Color) -> Self {
        self.visual().border_color = Some(color);
        self
    }

    /// Color of text and icons, inherited by children.
    fn text_color(mut self, color: Color) -> Self {
        self.visual().color = Some(color);
        self
    }

    /// Opacity of the element and its children.
    fn opacity(mut self, opacity: f32) -> Self {
        self.visual().opacity = Some(opacity);
        self
    }

    /// Radius of all corners.
    fn rounded(mut self, radius: f32) -> Self {
        self.visual().radii = Some(Corners::all(radius));
        self
    }

    /// Radius of every corner.
    fn corners(mut self, corners: Corners) -> Self {
        self.visual().radii = Some(corners);
        self
    }

    /// Adds a shadow.
    fn shadow(mut self, shadow: BoxShadow) -> Self {
        self.visual().shadow.get_or_insert_default().push(shadow);
        self
    }

    /// Paints the element and its children smaller or larger, without taking more or less place.
    fn scale(mut self, factor: f32) -> Self {
        self.visual().scale = Some(factor);
        self
    }

    /// Paints the element and its children away from their place.
    fn shift(mut self, x: f32, y: f32) -> Self {
        self.visual().shift = Some(Point::new(x, y));
        self
    }
}

impl Styled for Visual {
    fn visual(&mut self) -> &mut Visual {
        self
    }
}

fn length(value: f32) -> LengthPercentage {
    LengthPercentage::length(value)
}

fn offset(value: f32) -> LengthPercentageAuto {
    LengthPercentageAuto::length(value)
}

macro_rules! layout_methods {
    ($($(#[$doc:meta])* fn $name:ident($($argument:ident: $kind:ty),*) |$style:ident| $body:block)*) => {
        $(
            $(#[$doc])*
            fn $name(mut self $(, $argument: $kind)*) -> Self {
                let $style = self.layout_style();
                $body
                self
            }
        )*
    };
}

/// Methods for size, position and text, which stay the same in every state of an element.
pub trait LayoutStyled: Styled {
    /// The layout the methods change.
    fn layout_style(&mut self) -> &mut taffy::Style;

    /// The text properties the methods change.
    fn text_props(&mut self) -> &mut TextProps;

    layout_methods! {
        /// Lays out children in a row.
        fn flex() |style| {
            style.display = Display::Flex;
            style.flex_direction = FlexDirection::Row;
        }
        /// Lays out children in a column.
        fn flex_col() |style| {
            style.display = Display::Flex;
            style.flex_direction = FlexDirection::Column;
        }
        /// Removes the element from layout.
        fn hidden() |style| { style.display = Display::None; }
        /// Lets children continue in the next row.
        fn flex_wrap() |style| { style.flex_wrap = FlexWrap::Wrap; }
        /// Takes all remaining space and shrinks to nothing when needed.
        fn flex_1() |style| {
            style.flex_grow = 1.0;
            style.flex_shrink = 1.0;
            style.flex_basis = Dimension::length(0.0);
            style.min_size.width = offset(0.0);
            style.min_size.height = offset(0.0);
        }
        /// Share of the remaining space.
        fn grow(share: f32) |style| { style.flex_grow = share; }
        /// Never becomes smaller than its content.
        fn no_shrink() |style| { style.flex_shrink = 0.0; }
        /// Centers children across the direction of layout.
        fn items_center() |style| { style.align_items = AlignItems::CENTER; }
        /// Puts children at the start across the direction of layout.
        fn items_start() |style| { style.align_items = AlignItems::START; }
        /// Puts children at the end across the direction of layout.
        fn items_end() |style| { style.align_items = AlignItems::END; }
        /// Aligns children on the baseline of their text.
        fn items_baseline() |style| { style.align_items = AlignItems::BASELINE; }
        /// Centers children along the direction of layout.
        fn justify_center() |style| { style.justify_content = AlignContent::CENTER; }
        /// Puts children at the end along the direction of layout.
        fn justify_end() |style| { style.justify_content = AlignContent::END; }
        /// Spreads children along the direction of layout.
        fn justify_between() |style| { style.justify_content = AlignContent::SPACE_BETWEEN; }
        /// Overrides the alignment of this element across the parent's direction.
        fn self_start() |style| { style.align_self = Some(AlignItems::START); }
        /// Stretches this element across the parent's direction.
        fn self_stretch() |style| { style.align_self = Some(AlignItems::STRETCH); }
        /// Space between children.
        fn gap(value: f32) |style| {
            style.gap = taffy::Size { width: length(value), height: length(value) };
        }
        /// Padding on all sides.
        fn p(value: f32) |style| {
            style.padding = taffy::Rect::length(value);
        }
        /// Padding on the left and right.
        fn px(value: f32) |style| {
            style.padding.left = length(value);
            style.padding.right = length(value);
        }
        /// Padding on the top and bottom.
        fn py(value: f32) |style| {
            style.padding.top = length(value);
            style.padding.bottom = length(value);
        }
        /// Padding on the left.
        fn pl(value: f32) |style| { style.padding.left = length(value); }
        /// Padding on the right.
        fn pr(value: f32) |style| { style.padding.right = length(value); }
        /// Padding on the top.
        fn pt(value: f32) |style| { style.padding.top = length(value); }
        /// Padding on the bottom.
        fn pb(value: f32) |style| { style.padding.bottom = length(value); }
        /// Margin on all sides.
        fn m(value: f32) |style| {
            style.margin = taffy::Rect::length(value);
        }
        /// Margin on the left and right.
        fn mx(value: f32) |style| {
            style.margin.left = offset(value);
            style.margin.right = offset(value);
        }
        /// Margin on the top and bottom.
        fn my(value: f32) |style| {
            style.margin.top = offset(value);
            style.margin.bottom = offset(value);
        }
        /// Margin on the left.
        fn ml(value: f32) |style| { style.margin.left = offset(value); }
        /// Margin on the right.
        fn mr(value: f32) |style| { style.margin.right = offset(value); }
        /// Margin on the top.
        fn mt(value: f32) |style| { style.margin.top = offset(value); }
        /// Margin on the bottom.
        fn mb(value: f32) |style| { style.margin.bottom = offset(value); }
        /// Pushes the element to the right with a flexible margin.
        fn ml_auto() |style| { style.margin.left = LengthPercentageAuto::auto(); }
        /// Centers the element horizontally with flexible margins.
        fn mx_auto() |style| {
            style.margin.left = LengthPercentageAuto::auto();
            style.margin.right = LengthPercentageAuto::auto();
        }
        /// Width.
        fn w(value: f32) |style| { style.size.width = Dimension::length(value); }
        /// Height.
        fn h(value: f32) |style| { style.size.height = Dimension::length(value); }
        /// Width and height.
        fn size(value: f32) |style| {
            style.size = taffy::Size::length(value);
        }
        /// All of the parent's width.
        fn w_full() |style| { style.size.width = Dimension::percent(1.0); }
        /// All of the parent's height.
        fn h_full() |style| { style.size.height = Dimension::percent(1.0); }
        /// All of the parent.
        fn size_full() |style| {
            style.size = taffy::Size::percent(1.0);
        }
        /// Width as a share of the parent from 0 to 1.
        fn w_relative(share: f32) |style| { style.size.width = Dimension::percent(share); }
        /// Height as a share of the parent from 0 to 1.
        fn h_relative(share: f32) |style| { style.size.height = Dimension::percent(share); }
        /// Smallest width.
        fn min_w(value: f32) |style| { style.min_size.width = offset(value); }
        /// Smallest height.
        fn min_h(value: f32) |style| { style.min_size.height = offset(value); }
        /// Largest width.
        fn max_w(value: f32) |style| { style.max_size.width = offset(value); }
        /// Largest height.
        fn max_h(value: f32) |style| { style.max_size.height = offset(value); }
        /// Largest height as a share of the parent from 0 to 1.
        fn max_h_relative(share: f32) |style| {
            style.max_size.height = LengthPercentageAuto::percent(share);
        }
        /// Takes the element out of the flow and positions it within the parent.
        fn absolute() |style| { style.position = Position::Absolute; }
        /// Distance from the left edge of the parent.
        fn left(value: f32) |style| { style.inset.left = offset(value); }
        /// Distance from the right edge of the parent.
        fn right(value: f32) |style| { style.inset.right = offset(value); }
        /// Distance from the top edge of the parent.
        fn top(value: f32) |style| { style.inset.top = offset(value); }
        /// Distance from the bottom edge of the parent.
        fn bottom(value: f32) |style| { style.inset.bottom = offset(value); }
        /// Covers the parent.
        fn inset_0() |style| {
            style.position = Position::Absolute;
            style.inset = taffy::Rect::length(0.0);
        }
        /// Border width on all sides.
        fn border(value: f32) |style| {
            style.border = taffy::Rect::length(value);
        }
        /// Border width at the top.
        fn border_t(value: f32) |style| { style.border.top = length(value); }
        /// Border width at the bottom.
        fn border_b(value: f32) |style| { style.border.bottom = length(value); }
        /// Border width on the left.
        fn border_l(value: f32) |style| { style.border.left = length(value); }
        /// Border width on the right.
        fn border_r(value: f32) |style| { style.border.right = length(value); }
        /// Cuts off children at the edges.
        fn overflow_hidden() |style| {
            style.overflow = taffy::Point { x: Overflow::Hidden, y: Overflow::Hidden };
        }
    }

    /// Font family.
    fn font(mut self, family: FontFamily) -> Self {
        self.text_props().family = Some(family);
        self
    }

    /// Code font.
    fn mono(self) -> Self {
        self.font(FontFamily::Mono)
    }

    /// Font size; also sets a matching line height.
    fn text_size(mut self, size: f32) -> Self {
        self.text_props().size = Some(size);
        self
    }

    /// Distance between lines.
    fn line_height(mut self, height: f32) -> Self {
        self.text_props().line_height = Some(height);
        self
    }

    /// Font weight from 100 to 900.
    fn weight(mut self, weight: u16) -> Self {
        self.text_props().weight = Some(weight);
        self
    }

    /// Slanted text.
    fn italic(mut self) -> Self {
        self.text_props().italic = Some(true);
        self
    }

    /// Centers lines of text.
    fn text_center(mut self) -> Self {
        self.text_props().align = Some(0.5);
        self
    }

    /// Aligns lines of text to the right.
    fn text_right(mut self) -> Self {
        self.text_props().align = Some(1.0);
        self
    }

    /// Shortens text that does not fit with an ellipsis.
    fn truncate(mut self) -> Self {
        self.text_props().wrap = Some(Wrap::Ellipsis);
        self
    }

    /// Keeps every line of text on one line.
    fn no_wrap(mut self) -> Self {
        self.text_props().wrap = Some(Wrap::None);
        self
    }

    /// Breaks text between words, undoing [`truncate`](Self::truncate) of a parent.
    fn wrap_text(mut self) -> Self {
        self.text_props().wrap = Some(Wrap::Words);
        self
    }
}
