//! The dark theme of LookUp and the few controls of the editor.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use effectcore_core::{NodeKind, PortType};
use wui::scene::Outline;
use wui::{
    App, Color, Div, ElementId, InteractiveElement as _, LayoutStyled as _, MenuStyle, ParentElement as _, Point,
    SharedString, Styled as _, button, div, icon, slider, tab, text,
};

pub(crate) const CANVAS: Color = Color::hex(0x16181c);
pub(crate) const SURFACE: Color = Color::hex(0x1c1f24);
pub(crate) const RAISED: Color = Color::hex(0x24282e);
pub(crate) const HOVER: Color = Color::hexa(0xffffff0f);
pub(crate) const PRESSED: Color = Color::hexa(0xffffff1a);
pub(crate) const BORDER: Color = Color::hex(0x2a2e35);
pub(crate) const BORDER_STRONG: Color = Color::hex(0x3a3f48);
pub(crate) const TEXT: Color = Color::hex(0xe3e5e8);
pub(crate) const MUTED: Color = Color::hex(0xa0a6b0);
pub(crate) const ACCENT: Color = Color::hex(0x4a8df8);
pub(crate) const ON_ACCENT: Color = Color::hex(0xffffff);
pub(crate) const GOOD: Color = Color::hex(0x4fb86b);
pub(crate) const BAD: Color = Color::hex(0xf0616d);
pub(crate) const BUSY: Color = Color::hex(0xe0a83e);

pub(crate) const TEXT_SIZE: f32 = 13.0;
pub(crate) const SMALL: f32 = 12.0;
pub(crate) const TITLE_BAR: f32 = 44.0;
const WINDOW_BUTTON: f32 = 46.0;

/// Icons as lines in a square of 24 units.
#[derive(Debug, Clone)]
pub(crate) struct Icons {
    pub(crate) minimize: Option<Arc<Outline>>,
    pub(crate) maximize: Option<Arc<Outline>>,
    pub(crate) restore: Option<Arc<Outline>>,
    pub(crate) close: Option<Arc<Outline>>,
    pub(crate) play: Option<Arc<Outline>>,
    pub(crate) pause: Option<Arc<Outline>>,
    pub(crate) step: Option<Arc<Outline>>,
    pub(crate) rewind: Option<Arc<Outline>>,
    pub(crate) step_back: Option<Arc<Outline>>,
    pub(crate) repeat: Option<Arc<Outline>>,
    pub(crate) minus: Option<Arc<Outline>>,
    pub(crate) plus: Option<Arc<Outline>>,
    pub(crate) open: Option<Arc<Outline>>,
    pub(crate) save: Option<Arc<Outline>>,
    pub(crate) undo: Option<Arc<Outline>>,
    pub(crate) redo: Option<Arc<Outline>>,
    pub(crate) trash: Option<Arc<Outline>>,
    /// In a square of 10 units.
    pub(crate) diamond: Option<Arc<Outline>>,
    pub(crate) diamond_line: Option<Arc<Outline>>,
}

impl Icons {
    pub(crate) fn new() -> Self {
        let line = |path| Outline::from_svg_stroke(path, 1.6);
        Self {
            minimize: line("M5 12H19"),
            maximize: line("M6 6H18V18H6Z"),
            restore: line("M5 9H15V19H5ZM9 9V5H19V15H15"),
            close: line("M6 6L18 18M18 6L6 18"),
            play: Outline::from_svg("M7 5L19 12L7 19Z"),
            pause: line("M8 6V18M16 6V18"),
            step: line("M7 6L15 12L7 18ZM18 6V18"),
            rewind: line("M17 6L9 12L17 18ZM6 6V18"),
            step_back: line("M15 6L7 12L15 18"),
            repeat: line("M17 4L20 7L17 10M20 7H7A3 3 0 0 0 4 10V11M7 20L4 17L7 14M4 17H17A3 3 0 0 0 20 14V13"),
            minus: line("M7 12H17"),
            plus: line("M7 12H17M12 7V17"),
            open: line("M4 18V6H10L12 8H20V18Z"),
            save: line("M5 5H16L19 8V19H5ZM8 5V9H15V5M8 19V13H16V19"),
            undo: line("M9 5L5 9L9 13M5 9H14A5 5 0 0 1 14 19H10"),
            redo: line("M15 5L19 9L15 13M19 9H10A5 5 0 0 0 10 19H14"),
            trash: line("M5 7H19M10 7V5H14V7M7 7L8 19H16L17 7M10.5 10.5V15.5M13.5 10.5V15.5"),
            diamond: Outline::from_svg("M5 0L10 5L5 10L0 5Z"),
            diamond_line: Outline::from_svg_stroke("M5 0.8L9.2 5L5 9.2L0.8 5Z", 1.2),
        }
    }
}

/// Lines drawn by hand. Building one costs much more than drawing it, so they are kept.
#[derive(Debug, Clone, Default)]
pub(crate) struct Lines(Rc<RefCell<LineCache>>);

/// Lines by their path and the bits of their width.
type LineCache = HashMap<(String, u32), Arc<Outline>>;

impl Lines {
    /// Draws an SVG path whose zero is at `origin`.
    pub(crate) fn paint(&self, path: String, origin: Point, width: f32, color: Color, cx: &mut App) {
        const MOST: usize = 128;
        let mut lines = self.0.borrow_mut();
        let key = (path, width.to_bits());
        let line = lines
            .get(&key)
            .cloned()
            .or_else(|| Outline::from_svg_stroke(&key.0, width));
        let Some(line) = line else { return };
        cx.scene().shape(&line, origin, 1.0, color);
        if lines.len() >= MOST {
            lines.clear();
        }
        lines.insert(key, line);
    }
}

pub(crate) fn window_button(id: &'static str, label: &'static str, outline: Option<&Arc<Outline>>) -> Div {
    button(id, label)
        .flex()
        .items_center()
        .justify_center()
        .w(WINDOW_BUTTON)
        .h(TITLE_BAR - 1.0)
        .text_color(MUTED)
        .hover(|style| style.bg(HOVER).text_color(TEXT))
        .active(|style| style.bg(PRESSED))
        .children(outline.map(|outline| icon(outline, 24.0, 16.0)))
}

/// A button with a border.
pub(crate) fn secondary_button(id: &'static str, label: &'static str) -> Div {
    button(id, label)
        .flex()
        .items_center()
        .justify_center()
        .h(28.0)
        .px(12.0)
        .rounded(6.0)
        .border(1.0)
        .border_color(BORDER_STRONG)
        .bg(RAISED)
        .transition(120)
        .hover(|style| style.bg(BORDER_STRONG))
        .focus_visible(|style| style.border_color(ACCENT))
        .child(text(label))
}

/// The button for what should be done next.
pub(crate) fn primary_button(id: &'static str, label: &'static str) -> Div {
    secondary_button(id, label)
        .border_color(ACCENT)
        .bg(ACCENT)
        .text_color(ON_ACCENT)
        .hover(|style| style.bg(ACCENT.mix(ON_ACCENT, 0.12)))
        .focus_visible(|style| style.border_color(ON_ACCENT))
}

/// The box around some [`segment`]s.
pub(crate) fn segments() -> Div {
    div().flex().gap(2.0).p(2.0).rounded(7.0).bg(CANVAS)
}

/// One of several choices beside each other.
pub(crate) fn segment(id: impl Into<ElementId>, label: &'static str, is_chosen: bool) -> Div {
    tab(id, label, is_chosen)
        .flex()
        .items_center()
        .justify_center()
        .h(24.0)
        .px(10.0)
        .rounded(5.0)
        .text_color(MUTED)
        .hover(|style| style.text_color(TEXT))
        .checked_style(|style| style.bg(BORDER_STRONG).text_color(TEXT))
        .focus_visible(|style| style.text_color(ACCENT))
        .child(text(label))
}

/// The name in front of a track.
pub(crate) fn track_label(id: impl Into<ElementId>, label: String, color: Color, is_chosen: bool) -> Div {
    button(id, label.clone())
        .checked(is_chosen)
        .flex()
        .items_center()
        .no_shrink()
        .gap(8.0)
        .h_full()
        .px(12.0)
        .border_r(1.0)
        .border_color(BORDER)
        .text_size(SMALL)
        .hover(|style| style.bg(HOVER))
        .checked_style(|style| style.bg(ACCENT.opacity(0.22)))
        .focus_visible(|style| style.text_color(ACCENT))
        .child(div().size(7.0).no_shrink().rounded(3.0).bg(color))
        .child(div().flex_1().min_w(0.0).truncate().child(text(label)))
}

/// A slider below its name and value; `share` is between 0 and 1.
pub(crate) fn labeled_slider(
    label: &'static str,
    value: impl Into<SharedString>,
    share: f32,
    key: Option<Div>,
    on_change: impl Fn(f32, &mut App) + 'static,
) -> Div {
    let value = value.into();
    let track = slider(label, label, share, 0.02, on_change)
        .access_value(SharedString::clone(&value))
        .flex()
        .items_center()
        .w_full()
        .h(22.0)
        .rounded(6.0)
        .focus_visible(|style| style.bg(HOVER))
        .child(
            div()
                .absolute()
                .left(0.0)
                .right(0.0)
                .h(4.0)
                .rounded(2.0)
                .bg(BORDER_STRONG),
        )
        .child(div().h(4.0).w_relative(share).rounded(2.0).bg(ACCENT))
        .child(div().size(14.0).ml(-7.0).no_shrink().rounded(7.0).bg(TEXT));
    div()
        .flex_col()
        .gap(4.0)
        .child(
            div()
                .flex()
                .items_center()
                .gap(6.0)
                .children(key)
                .child(text(label))
                .child(div().flex_1())
                .child(div().text_color(MUTED).child(text(value))),
        )
        .child(track)
}

/// A square button with an icon.
pub(crate) fn icon_button(id: &'static str, label: &'static str, outline: Option<&Arc<Outline>>) -> Div {
    button(id, label)
        .flex()
        .items_center()
        .justify_center()
        .no_shrink()
        .size(28.0)
        .rounded(6.0)
        .border(1.0)
        .border_color(Color::hexa(0x0000_0000))
        .hover(|style| style.bg(HOVER))
        .active(|style| style.bg(PRESSED))
        .focus_visible(|style| style.border_color(ACCENT))
        .tooltip(move |_| tooltip(label))
        .children(outline.map(|outline| icon(outline, 24.0, 18.0)))
}

fn tooltip(label: &'static str) -> Div {
    div()
        .px(8.0)
        .py(4.0)
        .rounded(5.0)
        .border(1.0)
        .border_color(BORDER_STRONG)
        .bg(RAISED)
        .text_size(SMALL)
        .text_color(TEXT)
        .child(text(label))
}

/// The box of a question in the middle of the window.
pub(crate) fn card() -> Div {
    div()
        .flex_col()
        .gap(12.0)
        .p(20.0)
        .w(400.0)
        .rounded(10.0)
        .border(1.0)
        .border_color(BORDER_STRONG)
        .bg(RAISED)
        .text_size(TEXT_SIZE)
        .text_color(TEXT)
}

/// The heading of a part of a list.
pub(crate) fn section(label: &'static str) -> Div {
    div()
        .px(8.0)
        .py(4.0)
        .text_size(SMALL)
        .weight(600)
        .text_color(MUTED)
        .child(text(label))
}

/// The heading of a part of a list that can be folded up.
pub(crate) fn group_row(id: impl Into<ElementId>, label: &'static str, is_open: bool) -> Div {
    button(id, label)
        .flex()
        .items_center()
        .no_shrink()
        .gap(6.0)
        .h(28.0)
        .px(8.0)
        .rounded(6.0)
        .border(1.0)
        .border_color(Color::hexa(0x0000_0000))
        .text_size(SMALL)
        .weight(600)
        .text_color(if is_open { TEXT } else { MUTED })
        .hover(|style| style.bg(HOVER))
        .focus_visible(|style| style.border_color(ACCENT))
        .child(text(if is_open { "−" } else { "+" }))
        .child(text(label))
}

/// A line of a list with a colored mark.
pub(crate) fn list_row(id: impl Into<ElementId>, label: &'static str, color: Color, is_chosen: bool) -> Div {
    button(id, label)
        .checked(is_chosen)
        .flex()
        .items_center()
        .no_shrink()
        .gap(9.0)
        .h(30.0)
        .px(8.0)
        .rounded(6.0)
        .border(1.0)
        .border_color(Color::hexa(0x0000_0000))
        .hover(|style| style.bg(HOVER))
        .checked_style(|style| style.bg(ACCENT.opacity(0.22)))
        .focus_visible(|style| style.border_color(ACCENT))
        .child(div().size(8.0).no_shrink().rounded(3.0).bg(color))
        .child(text(label))
}

/// Color of what comes out of a node, the same as of the links it fits to.
pub(crate) fn node_color(kind: NodeKind) -> Color {
    kind.output().map_or(Color::hex(0xc3c8d0), port_color)
}

/// Color of the links between ports of a type.
pub(crate) fn port_color(ty: PortType) -> Color {
    match ty {
        PortType::Shape => Color::hex(0x56b6c2),
        PortType::Emission => Color::hex(0xe8904a),
        PortType::Force => Color::hex(0xa884f0),
        PortType::Simulation => Color::hex(0x5f9cf5),
        PortType::Light => Color::hex(0xe8c95a),
    }
}

/// What comes out of an output.
pub(crate) fn port_label(ty: PortType) -> &'static str {
    match ty {
        PortType::Shape => "Kształt",
        PortType::Emission => "Emisja",
        PortType::Force => "Siła",
        PortType::Simulation => "Symulacja",
        PortType::Light => "Światło",
    }
}

/// How menus look.
pub(crate) fn menu_style() -> MenuStyle {
    MenuStyle {
        panel: |panel, _| {
            panel
                .p(4.0)
                .min_w(190.0)
                .rounded(8.0)
                .border(1.0)
                .border_color(BORDER_STRONG)
                .bg(RAISED)
                .text_size(TEXT_SIZE)
                .text_color(TEXT)
        },
        item: |row, item, is_highlighted, _| {
            let color = NodeKind::ALL.into_iter().find(|kind| kind.label() == &**item.label());
            let row = row
                .flex()
                .items_center()
                .gap(9.0)
                .h(28.0)
                .px(10.0)
                .rounded(5.0)
                .disabled_style(|style| style.opacity(0.4))
                .children(color.map(|kind| div().size(8.0).no_shrink().rounded(3.0).bg(node_color(kind))))
                .child(text(SharedString::clone(item.label())));
            if is_highlighted { row.bg(PRESSED) } else { row }
        },
        separator: |_| div().h(1.0).my(4.0).bg(BORDER),
    }
}
