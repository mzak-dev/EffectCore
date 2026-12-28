use std::fmt;
use std::rc::Rc;

use crate::SharedString;
use crate::app::{App, Context};
use crate::div::{Div, InteractiveElement, div};
use crate::element::{IntoElement, ParentElement, Render};
use crate::frame::Role;
use crate::keymap::Action;
use crate::style::LayoutStyled;
use crate::window::FocusHandle;

type Run = Rc<dyn Fn(&mut App)>;

/// An entry of a [`Menu`].
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    shortcut: Option<SharedString>,
    detail: Option<SharedString>,
    checked: Option<bool>,
    disabled: bool,
    separator_before: bool,
    run: Run,
}

impl fmt::Debug for MenuItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MenuItem")
            .field("label", &self.label)
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

impl MenuItem {
    /// An entry that runs a function.
    pub fn new(label: impl Into<SharedString>, run: impl Fn(&mut App) + 'static) -> Self {
        Self {
            label: label.into(),
            shortcut: None,
            detail: None,
            checked: None,
            disabled: false,
            separator_before: false,
            run: Rc::new(run),
        }
    }

    /// An entry that dispatches an action and shows its keys.
    pub fn action(label: impl Into<SharedString>, action: Action, cx: &App) -> Self {
        let mut item = Self::new(label, move |cx| {
            cx.dispatch(action);
        });
        item.shortcut = cx.keys_for(action).map(Into::into);
        item
    }

    /// Secondary text after the label.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Shows keys that do the same as the function.
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Shows whether the entry is chosen.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Makes the entry impossible to choose.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws a line above the entry.
    #[must_use]
    pub fn separated(mut self) -> Self {
        self.separator_before = true;
        self
    }

    /// Text of the entry.
    pub fn label(&self) -> &SharedString {
        &self.label
    }

    /// Keys that do the same.
    pub fn shortcut(&self) -> Option<&SharedString> {
        self.shortcut.as_ref()
    }

    /// Secondary text.
    pub fn detail_text(&self) -> Option<&SharedString> {
        self.detail.as_ref()
    }

    /// Whether the entry is chosen, if it can be.
    pub fn is_checked(&self) -> Option<bool> {
        self.checked
    }
}

/// Looks of menus; the application stores one with [`App::set_global`].
#[derive(Debug, Clone, Copy)]
pub struct MenuStyle {
    /// Styles the box around the entries.
    pub panel: fn(Div, &App) -> Div,
    /// Styles an entry and adds its content; the flag tells whether it is highlighted.
    pub item: fn(Div, &MenuItem, bool, &App) -> Div,
    /// The line between groups.
    pub separator: fn(&App) -> Div,
}

/// Sent when a menu should be closed.
#[derive(Debug, Clone, Copy)]
pub struct MenuDismissed;

/// A list of commands operated with the mouse or the arrow keys. Show it in an [`Overlay`](crate::Overlay).
#[derive(Debug)]
pub struct Menu {
    items: Vec<MenuItem>,
    highlighted: Option<usize>,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
}

impl Menu {
    /// Creates a menu and gives it keyboard focus.
    pub fn new(items: Vec<MenuItem>, cx: &mut Context<'_, Self>) -> Self {
        let focus = cx.focus_handle();
        let previous_focus = cx.focused();
        cx.focus(&focus);
        Self {
            highlighted: items.iter().position(|item| item.checked == Some(true)),
            items,
            focus,
            previous_focus,
        }
    }

    /// Closes the menu and returns focus to where it was.
    pub fn dismiss(&mut self, cx: &mut Context<'_, Self>) {
        if cx.is_focused(&self.focus)
            && let Some(previous) = self.previous_focus.take()
        {
            cx.focus(&previous);
        }
        cx.emit(MenuDismissed);
    }

    fn choose(&mut self, index: usize, cx: &mut Context<'_, Self>) {
        if let Some(item) = self.items.get(index).filter(|item| !item.disabled) {
            let run = Rc::clone(&item.run);
            self.dismiss(cx);
            // Runs after focus is back, so actions reach the element the menu was opened from.
            let app: &mut App = cx;
            app.defer(move |cx| run(cx));
        }
    }

    fn step(&mut self, down: bool, cx: &mut Context<'_, Self>) {
        let count = self.items.len();
        let mut index = self.highlighted.unwrap_or(if down { count.wrapping_sub(1) } else { 0 });
        for _ in 0..count {
            index = if down {
                (index + 1) % count
            } else {
                (index + count - 1) % count
            };
            if !self.items[index].disabled {
                self.highlighted = Some(index);
                break;
            }
        }
        cx.notify();
    }
}

impl Render for Menu {
    fn render(&mut self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let style = *cx.global::<MenuStyle>();
        let mut panel = (style.panel)(div().flex_col(), cx)
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &crate::KeyEvent, cx| {
                match event.key.as_str() {
                    "down" => this.step(true, cx),
                    "up" => this.step(false, cx),
                    "enter" | "space" => {
                        if let Some(index) = this.highlighted {
                            this.choose(index, cx);
                        }
                    }
                    "tab" => {}
                    _ => return,
                }
                cx.stop_propagation();
            }));
        for (index, item) in self.items.iter().enumerate() {
            if item.separator_before && index > 0 {
                panel = panel.child((style.separator)(cx));
            }
            let highlighted = self.highlighted == Some(index);
            let row = div()
                .id(("menu-item", index))
                .role(Role::MenuItem, SharedString::clone(&item.label))
                .disabled(item.disabled)
                .when_some(item.checked, InteractiveElement::checked);
            let weak = cx.weak();
            let row = (style.item)(row, item, highlighted, cx)
                .on_click(cx.listener(move |this, _: &crate::ClickEvent, cx| this.choose(index, cx)))
                .on_hover(move |inside, cx| {
                    weak.update(cx, |this, cx| {
                        this.highlighted = inside.then_some(index);
                        cx.notify();
                    });
                });
            panel = panel.child(row);
        }
        panel
    }
}
