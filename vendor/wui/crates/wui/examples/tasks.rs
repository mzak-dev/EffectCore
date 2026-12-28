//! A list of tasks: state, input, keys, movement and looks in one file.
//!
//! `cargo run --example tasks` opens a window, `cargo run --example tasks -- out/tasks.png` draws a picture without
//! one.

#![expect(clippy::print_stderr, reason = "an example without a log")]

use std::path::Path;
use std::process::ExitCode;

use wui::{
    Action, App, ClickEvent, Color, Context, Div, Entity, Harness, InteractiveElement as _, IntoElement, KeyBinding,
    LayoutStyled as _, ParentElement as _, Render, Size, Styled as _, TextField, TextFieldEvent, TextFieldStyle,
    WindowOptions, button, checkbox, div, text, text_field,
};

const GROUND: Color = Color::hex(0x15171c);
const SURFACE: Color = Color::hex(0x20232b);
const HOVERED: Color = Color::hex(0x2a2e38);
const BORDER: Color = Color::hex(0x3a3f4d);
const TEXT: Color = Color::hex(0xf2f3f7);
const MUTED: Color = Color::hex(0x9aa0b0);
const ACCENT: Color = Color::hex(0x4a8cff);

const CLEAR_DONE: Action = Action("tasks::ClearDone");

struct Task {
    name: String,
    is_done: bool,
}

struct Tasks {
    tasks: Vec<Task>,
    field: Entity<TextField>,
}

impl Tasks {
    fn new(cx: &mut Context<'_, Self>) -> Self {
        let field = cx.new_entity(|cx| TextField::new(cx).placeholder("What is next?"));
        cx.subscribe(&field, |this, field, event: &TextFieldEvent, cx| {
            if matches!(event, TextFieldEvent::Submitted) {
                let name = field.read(cx).text().trim().to_owned();
                if !name.is_empty() {
                    this.tasks.push(Task { name, is_done: false });
                    field.update(cx, |field, cx| field.set_text("", cx));
                }
                cx.notify();
            }
        });
        Self {
            tasks: Vec::new(),
            field,
        }
    }

    fn clear_done(&mut self, cx: &mut Context<'_, Self>) {
        self.tasks.retain(|task| !task.is_done);
        cx.notify();
    }

    fn row(&self, index: usize, cx: &Context<'_, Self>) -> Div {
        let task = &self.tasks[index];
        checkbox(("task", index), task.name.clone(), task.is_done)
            .flex()
            .items_center()
            .gap(10.0)
            .p(10.0)
            .rounded(8.0)
            .transition(120)
            .hover(|style| style.bg(HOVERED))
            .on_click(cx.listener(move |this, _: &ClickEvent, cx| {
                this.tasks[index].is_done ^= true;
                cx.notify();
            }))
            .child(
                div()
                    .size(16.0)
                    .rounded(5.0)
                    .border(1.5)
                    .border_color(if task.is_done { ACCENT } else { BORDER })
                    .bg(if task.is_done { ACCENT } else { SURFACE }),
            )
            .child(
                div()
                    .text_color(if task.is_done { MUTED } else { TEXT })
                    .child(text(task.name.clone())),
            )
    }
}

impl Render for Tasks {
    fn render(&mut self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let left = self.tasks.iter().filter(|task| !task.is_done).count();
        let style = TextFieldStyle {
            caret: ACCENT,
            selection: ACCENT.opacity(0.35),
            placeholder: MUTED,
        };
        let mut list = div().flex().flex_col().flex_1().min_h(0.0).scroll_y();
        for index in 0..self.tasks.len() {
            list = list.child(self.row(index, cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(12.0)
            .p(20.0)
            .pt(44.0)
            .bg(GROUND)
            .text_color(TEXT)
            .text_size(14.0)
            .on_action(CLEAR_DONE, cx.callback(Self::clear_done))
            .child(
                text_field(&self.field, style, cx)
                    .p(10.0)
                    .rounded(8.0)
                    .border(1.0)
                    .border_color(BORDER)
                    .bg(SURFACE)
                    .focus(|style| style.border_color(ACCENT)),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_color(MUTED)
                    .child(text(format!("Left: {left}")))
                    .child(
                        button("clear", "Clear done")
                            .p(8.0)
                            .rounded(6.0)
                            .hover(|style| style.bg(HOVERED).text_color(TEXT))
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.clear_done(cx)))
                            .child(text("Clear done")),
                    ),
            )
    }
}

fn start(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("cmd-backspace", CLEAR_DONE, None)]);
    let tasks = cx.new_entity(Tasks::new);
    cx.set_root(tasks);
}

/// Uses the list like a person and saves what it looks like.
fn draw(path: &Path) -> Result<(), wui::render::Error> {
    let mut harness = Harness::new(Size::new(420.0, 360.0), 2.0);
    start(&mut harness.cx);
    harness.settle();
    harness.click("What is next?");
    for name in ["Draw the window", "Shape the text", "Move things"] {
        harness.type_text(name);
        harness.press("enter");
    }
    harness.click("Draw the window");
    harness.save_snapshot(path)
}

fn main() -> ExitCode {
    let result = if let Some(path) = std::env::args_os().nth(1) {
        draw(Path::new(&path)).map_err(|error| error.to_string())
    } else {
        let options = WindowOptions {
            title: "Tasks".to_owned(),
            size: Size::new(420.0, 520.0),
            min_size: Size::new(320.0, 240.0),
        };
        wui::run(App::new(), options, start).map_err(|error| error.to_string())
    };
    if let Err(error) = result {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
