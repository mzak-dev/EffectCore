use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use taffy::NodeId;
use web_time::{Duration, Instant};
use wui_scene::{Color, Point, Rect, Size};
use wui_text::{Paragraph, Wrap};

use crate::SharedString;
use crate::app::{App, Context};
use crate::div::{Div, InteractiveElement, div};
use crate::element::{AnyElement, Element, IntoElement, ParentElement};
use crate::entity::Entity;
use crate::event::{CursorStyle, DragEvent, DragPhase, KeyEvent, TextInput};
use crate::executor::Task;
use crate::frame::Role;
use crate::layout::MeasuredText;
use crate::style::ResolvedText;
use crate::text_edit::{next_boundary, next_word, previous_boundary, previous_word, word_at};
use crate::window::FocusHandle;

const BLINK: Duration = Duration::from_millis(530);
/// Typing within this time is undone in one step.
const UNDO_GROUP: Duration = Duration::from_millis(600);
const BULLET: &str = "•";

/// What happened to a [`TextField`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFieldEvent {
    /// The text is different.
    Changed,
    /// Enter was pressed in a single-line field, or with Command in a multi-line one.
    Submitted,
}

/// Colors of a text field.
#[derive(Debug, Clone, Copy)]
pub struct TextFieldStyle {
    /// The caret.
    pub caret: Color,
    /// Background of selected text.
    pub selection: Color,
    /// Text shown while the field is empty.
    pub placeholder: Color,
}

#[derive(Debug, Clone)]
struct Snapshot {
    content: String,
    selection: Range<usize>,
    reversed: bool,
}

/// How the last edit was made, for grouping undo steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

/// Editable text with selection, undo, clipboard and input methods.
#[derive(Debug)]
pub struct TextField {
    content: String,
    placeholder: SharedString,
    selection: Range<usize>,
    /// Whether the caret is at the start of the selection.
    reversed: bool,
    /// Unfinished text of an input method.
    marked: Option<Range<usize>>,
    multi_line: bool,
    masked: bool,
    focus: FocusHandle,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<(EditKind, Instant)>,
    /// Horizontal position kept while moving through shorter lines.
    column: Option<f32>,
    drag_origin: Range<usize>,
    active_since: Instant,
    blink: Option<Task>,
    // Known after the first paint.
    paragraph: Option<Rc<Paragraph>>,
    origin: Point,
    scroll: Point,
    /// Width and alignment of the lines.
    alignment: (f32, f32),
}

impl TextField {
    /// Creates an empty field with one line.
    pub fn new(cx: &mut Context<'_, Self>) -> Self {
        Self {
            content: String::new(),
            placeholder: "".into(),
            selection: 0..0,
            reversed: false,
            marked: None,
            multi_line: false,
            masked: false,
            focus: cx.focus_handle(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            column: None,
            drag_origin: 0..0,
            active_since: cx.now(),
            blink: None,
            paragraph: None,
            origin: Point::default(),
            scroll: Point::default(),
            alignment: (0.0, 0.0),
        }
    }

    /// Text shown while the field is empty; also its accessible name.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Allows several lines; Enter inserts a line break.
    #[must_use]
    pub fn multi_line(mut self) -> Self {
        self.multi_line = true;
        self
    }

    /// Shows dots instead of the text and keeps it away from the clipboard, for passwords.
    #[must_use]
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    /// The current text.
    pub fn text(&self) -> &str {
        &self.content
    }

    /// Handle for giving the field keyboard focus.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Replaces the text without an event and forgets the undo history.
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<'_, Self>) {
        self.content = text.into();
        self.selection = self.content.len()..self.content.len();
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
        cx.notify();
    }

    /// Selects everything.
    pub fn select_all(&mut self, cx: &mut Context<'_, Self>) {
        self.selection = 0..self.content.len();
        self.reversed = false;
        cx.notify();
    }

    fn caret(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn touch(&mut self, cx: &mut Context<'_, Self>) {
        self.active_since = cx.now();
        cx.notify();
    }

    fn move_to(&mut self, index: usize, extend: bool, cx: &mut Context<'_, Self>) {
        if extend {
            let anchor = if self.reversed {
                self.selection.end
            } else {
                self.selection.start
            };
            self.reversed = index < anchor;
            self.selection = anchor.min(index)..anchor.max(index);
        } else {
            self.selection = index..index;
            self.reversed = false;
        }
        self.last_edit = None;
        self.touch(cx);
    }

    fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind, cx: &mut Context<'_, Self>) {
        let now = cx.now();
        let continues = self.last_edit.is_some_and(|(last, time)| {
            last == kind && kind != EditKind::Other && now.duration_since(time) < UNDO_GROUP
        });
        if !continues {
            self.undo.push(self.snapshot());
        }
        self.redo.clear();
        self.last_edit = Some((kind, now));
        self.content.replace_range(range.clone(), text);
        let caret = range.start + text.len();
        self.selection = caret..caret;
        self.reversed = false;
        self.column = None;
        self.touch(cx);
        cx.emit(TextFieldEvent::Changed);
    }

    fn insert(&mut self, text: &str, kind: EditKind, cx: &mut Context<'_, Self>) {
        let text = if self.multi_line {
            text.replace("\r\n", "\n")
        } else {
            text.replace(['\n', '\r'], " ")
        };
        let range = self.marked.take().unwrap_or(self.selection.clone());
        self.replace(range, &text, kind, cx);
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selection: self.selection.clone(),
            reversed: self.reversed,
        }
    }

    fn time_travel(&mut self, back: bool, cx: &mut Context<'_, Self>) {
        let current = self.snapshot();
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(snapshot) = from.pop() {
            to.push(current);
            self.content = snapshot.content;
            self.selection = snapshot.selection;
            self.reversed = snapshot.reversed;
            self.last_edit = None;
            self.touch(cx);
            cx.emit(TextFieldEvent::Changed);
        }
    }

    fn on_text(&mut self, input: &TextInput, cx: &mut Context<'_, Self>) {
        match input {
            TextInput::Commit(text) => self.insert(text, EditKind::Typing, cx),
            TextInput::Preedit { text, cursor } => {
                let range = self.marked.take().unwrap_or(self.selection.clone());
                if text.is_empty() && range.is_empty() {
                    return;
                }
                let start = range.start;
                self.replace(range, text, EditKind::Typing, cx);
                if !text.is_empty() {
                    self.marked = Some(start..start + text.len());
                    if let Some(cursor) = cursor {
                        self.selection = start + cursor.start.min(text.len())..start + cursor.end.min(text.len());
                    }
                }
            }
        }
    }

    /// Start and end of the visual line at `index`.
    fn line_at(&self, index: usize) -> Range<usize> {
        let line = self
            .paragraph
            .as_ref()
            .and_then(|paragraph| paragraph.lines().get(paragraph.line_for_index(index)));
        line.map_or(0..self.content.len(), |line| line.range.clone())
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "private; both come straight from the pressed key"
    )]
    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<'_, Self>) {
        let Some(paragraph) = self.paragraph.clone() else {
            return;
        };
        let position = paragraph.caret(self.caret());
        let x = *self.column.get_or_insert(position.x);
        let y = position.y + paragraph.line_height() * if down { 1.5 } else { -0.5 };
        let index = if y < 0.0 {
            0
        } else if y > paragraph.size().height {
            self.content.len()
        } else {
            paragraph.index_for_point(Point::new(x, y))
        };
        self.move_to(index, extend, cx);
        self.column = Some(x);
    }

    /// Handles a key; returns whether it did something.
    #[expect(clippy::too_many_lines, reason = "one arm per key reads best in one place")]
    fn on_key(&mut self, event: &KeyEvent, cx: &mut Context<'_, Self>) -> bool {
        let modifiers = event.modifiers;
        let (command, control, alt, shift) = (modifiers.command, modifiers.control, modifiers.alt, modifiers.shift);
        let caret = self.caret();
        let has_selection = !self.selection.is_empty();
        if event.key != "up" && event.key != "down" {
            self.column = None;
        }
        // The usual keys of macOS text fields, including the Emacs-style ones.
        let key = match (control, event.key.as_str()) {
            (true, "b") => "left",
            (true, "f") => "right",
            (true, "p") => "up",
            (true, "n") => "down",
            (true, "h") => "backspace",
            (true, "d") => "delete",
            (true, "a") => "home",
            (true, "e") => "end",
            (true, "k") => {
                let end = self
                    .line_at(caret)
                    .end
                    .max(next_boundary(&self.content, caret).min(self.content.len()));
                let end = if self.line_at(caret).end > caret {
                    self.line_at(caret).end
                } else {
                    end
                };
                self.replace(caret..end, "", EditKind::Other, cx);
                return true;
            }
            (true, _) => return false,
            (false, key) => key,
        };
        match key {
            "left" => {
                let target = if command {
                    self.line_at(caret).start
                } else if alt {
                    previous_word(&self.content, caret)
                } else if has_selection && !shift {
                    self.selection.start
                } else {
                    previous_boundary(&self.content, caret)
                };
                self.move_to(target, shift, cx);
            }
            "right" => {
                let target = if command {
                    self.line_at(caret).end
                } else if alt {
                    next_word(&self.content, caret)
                } else if has_selection && !shift {
                    self.selection.end
                } else {
                    next_boundary(&self.content, caret)
                };
                self.move_to(target, shift, cx);
            }
            "up" | "down" if !self.multi_line => return false,
            "up" if command => self.move_to(0, shift, cx),
            "down" if command => self.move_to(self.content.len(), shift, cx),
            "up" => self.vertical(false, shift, cx),
            "down" => self.vertical(true, shift, cx),
            "home" => self.move_to(self.line_at(caret).start, shift, cx),
            "end" => self.move_to(self.line_at(caret).end, shift, cx),
            "backspace" | "delete" => {
                let range = if has_selection {
                    self.selection.clone()
                } else if key == "delete" {
                    let end = if alt {
                        next_word(&self.content, caret)
                    } else {
                        next_boundary(&self.content, caret)
                    };
                    caret..end
                } else if command {
                    self.line_at(caret).start..caret
                } else if alt {
                    previous_word(&self.content, caret)..caret
                } else {
                    previous_boundary(&self.content, caret)..caret
                };
                if !range.is_empty() {
                    self.replace(range, "", EditKind::Deleting, cx);
                }
            }
            "enter" if !self.multi_line || command => cx.emit(TextFieldEvent::Submitted),
            "enter" => self.insert("\n", EditKind::Other, cx),
            "a" if command => self.select_all(cx),
            "c" | "x" if command => {
                if has_selection && !self.masked {
                    cx.write_clipboard(&self.content[self.selection.clone()]);
                    if key == "x" {
                        self.replace(self.selection.clone(), "", EditKind::Other, cx);
                    }
                }
            }
            "v" if command => {
                if let Some(text) = cx.read_clipboard() {
                    self.insert(&text, EditKind::Other, cx);
                }
            }
            "z" if command => self.time_travel(!shift, cx),
            _ => return false,
        }
        true
    }

    fn on_drag(&mut self, event: &DragEvent, cx: &mut Context<'_, Self>) {
        let Some(paragraph) = self.paragraph.clone() else {
            return;
        };
        let mut point = Point::new(event.position.x - self.origin.x, event.position.y - self.origin.y);
        point.x -= paragraph.line_offset(point.y, self.alignment);
        let index = self.unmask(paragraph.index_for_point(point));
        let unit = |index: usize| match event.click_count {
            1 => index..index,
            2 if !self.masked => word_at(&self.content, index),
            _ => 0..self.content.len(),
        };
        let range = unit(index);
        match event.phase {
            DragPhase::Start if event.modifiers.shift => {
                self.move_to(index, true, cx);
                self.drag_origin = if self.reversed {
                    self.selection.end..self.selection.end
                } else {
                    self.selection.start..self.selection.start
                };
            }
            DragPhase::Start => {
                self.drag_origin = range.clone();
                self.selection = range;
                self.reversed = false;
                self.last_edit = None;
                self.touch(cx);
            }
            DragPhase::Move => {
                self.reversed = range.start < self.drag_origin.start;
                self.selection = self.drag_origin.start.min(range.start)..self.drag_origin.end.max(range.end);
                self.touch(cx);
            }
            DragPhase::End => {}
        }
    }

    /// The text as shown: dots for passwords.
    fn shown(&self) -> SharedString {
        if self.masked {
            BULLET.repeat(self.content.chars().count()).into()
        } else {
            self.content.as_str().into()
        }
    }

    /// Position in the shown text for a position in the content.
    fn mask(&self, index: usize) -> usize {
        if self.masked {
            self.content[..index].chars().count() * BULLET.len()
        } else {
            index
        }
    }

    fn unmask(&self, index: usize) -> usize {
        if self.masked {
            let number = index / BULLET.len();
            self.content
                .char_indices()
                .nth(number)
                .map_or(self.content.len(), |(offset, _)| offset)
        } else {
            index
        }
    }
}

/// Shows a [`TextField`]. The result is a box that can be styled further; the text fills it.
pub fn text_field(field: &Entity<TextField>, style: TextFieldStyle, cx: &App) -> Div {
    let state = field.read(cx);
    let weak = field.downgrade();
    let dragged = field.downgrade();
    // Assistive technology must not read a password.
    let value = if state.masked { "" } else { state.text() };
    div()
        .track_focus(&state.focus)
        .key_context("TextField")
        .role(Role::TextField, Arc::clone(&state.placeholder))
        .access_value(value)
        .cursor(CursorStyle::Text)
        .on_key_down(move |event, cx| {
            if weak.update(cx, |field, cx| field.on_key(event, cx)) == Some(true) {
                cx.stop_propagation();
            }
        })
        .on_drag(move |event, cx| {
            dragged.update(cx, |field, cx| field.on_drag(event, cx));
        })
        .child(FieldElement {
            field: field.clone(),
            style,
            text: None,
        })
}

struct FieldElement {
    field: Entity<TextField>,
    style: TextFieldStyle,
    text: Option<ResolvedText>,
}

impl IntoElement for FieldElement {
    fn into_element(self) -> AnyElement {
        AnyElement::new(self)
    }
}

impl Element for FieldElement {
    fn layout(&mut self, cx: &mut App) -> NodeId {
        let mut resolved = cx.window.text.clone();
        let field = self.field.read(cx);
        resolved.wrap = if field.multi_line { Wrap::Words } else { Wrap::None };
        let line_height = resolved.style.line_height;
        let mut style = taffy::Style::default();
        style.size.width = taffy::Dimension::percent(1.0);
        let node = if field.multi_line {
            let content = if field.content.is_empty() {
                Arc::clone(&field.placeholder)
            } else {
                field.shown()
            };
            style.min_size.height = taffy::LengthPercentageAuto::length(line_height);
            let measured = MeasuredText {
                content,
                style: resolved.style.clone(),
                spans: Rc::from([]),
                wrap: Wrap::Words,
            };
            cx.window.layout.text(style, measured)
        } else {
            style.size.height = taffy::Dimension::length(line_height);
            cx.window.layout.node(style, &[])
        };
        self.text = Some(resolved);
        node
    }

    fn prepaint(&mut self, _bounds: Rect, _cx: &mut App) {}

    fn paint(&mut self, bounds: Rect, cx: &mut App) {
        let Some(resolved) = self.text.take() else { return };
        let field = self.field.read(cx);
        let shown = field.shown();
        let empty = shown.is_empty();
        let content = if empty { Arc::clone(&field.placeholder) } else { shown };
        let multi_line = field.multi_line;
        let selection = field.mask(field.selection.start)..field.mask(field.selection.end);
        let caret_index = field.mask(field.caret());
        let marked = field.marked.clone();
        let focused = cx.is_focused(&field.focus);
        let since = field.active_since;
        let mut scroll = field.scroll;

        let paragraph = cx
            .text
            .layout(&content, &resolved.style, &[], Some(bounds.width), resolved.wrap);
        // The placeholder is only a picture; the caret belongs to the empty text.
        let editable = if empty {
            cx.text.layout("", &resolved.style, &[], None, Wrap::None)
        } else {
            Rc::clone(&paragraph)
        };
        let line_height = resolved.style.line_height;
        let alignment = (bounds.width, resolved.align);
        let aligned = |rect: Rect| {
            let offset = editable.line_offset(rect.center().y, alignment);
            rect.translate(Point::new(offset, 0.0))
        };
        let mut caret = editable.caret(caret_index);
        caret.x += editable.line_offset(caret.y + line_height * 0.5, alignment);
        if multi_line {
            scroll = Point::default();
        } else {
            let width = editable.size().width + 2.0;
            scroll.x = scroll.x.max(caret.x + 2.0 - bounds.width).min(caret.x);
            scroll.x = scroll.x.clamp(0.0, (width - bounds.width).max(0.0));
        }
        let origin = Point::new(bounds.x - scroll.x, bounds.y - scroll.y);

        let color = if empty { self.style.placeholder } else { cx.window.color };
        let scale = cx.window.scale;
        let scene = &mut cx.window.scene;
        scene.push_clip(bounds.inflate(1.0), 0.0);
        if focused && !selection.is_empty() {
            for rect in editable.selection(selection) {
                scene.fill(aligned(rect).translate(origin), self.style.selection, 2.0);
            }
        }
        paragraph.paint(scene, origin, alignment, color, &[]);
        if let Some(marked) = marked {
            for rect in editable.selection(marked).into_iter().map(aligned) {
                let line = Rect::new(rect.x, rect.bottom() - 2.0, rect.width, 1.0);
                scene.fill(line.translate(origin), cx.window.color, 0.0);
            }
        }
        let caret_rect = Rect::new(scale.snap(origin.x + caret.x), origin.y + caret.y, 1.5, line_height);
        let elapsed = cx.now().duration_since(since);
        let visible = (elapsed.as_millis() / BLINK.as_millis()).is_multiple_of(2);
        if focused && visible && cx.window.active {
            cx.window.scene.fill(caret_rect, self.style.caret, 0.0);
        }
        cx.window.scene.pop_clip();

        let target = self.field.downgrade();
        self.field.update(cx, |field, cx| {
            field.paragraph = Some(editable);
            field.alignment = alignment;
            field.origin = origin;
            field.scroll = scroll;
            field.blink = (focused && cx.is_window_active()).then(|| cx.app_after_blink());
        });
        if focused {
            cx.handle_text_input(caret_rect, move |input, cx| {
                target.update(cx, |field, cx| field.on_text(&input, cx));
            });
        }
    }
}

impl App {
    /// Redraws when a blinking caret changes next.
    pub(crate) fn app_after_blink(&mut self) -> Task {
        self.after(BLINK, App::refresh)
    }
}

impl TextField {
    /// Size of the text as last painted.
    pub fn text_size(&self) -> Size {
        self.paragraph
            .as_ref()
            .map_or_else(Size::default, |paragraph| paragraph.size())
    }
}
