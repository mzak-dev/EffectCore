//! A small retained-state, immediate-element UI framework in the style of GPUI.
//!
//! State lives in [`Entity`] values owned by the [`App`]. For every frame the root view builds a tree of elements,
//! which is laid out with flexbox, checked for what is under the mouse and painted into a [`wui_scene::Scene`].
//! The library has behavior but no looks: every color comes from the application.
//!
//! [`run`] opens a window; [`Harness`] drives the same application without one, for tests and pictures.
//!
//! ```
//! use wui::{
//!     ClickEvent, Context, Harness, InteractiveElement as _, IntoElement, ParentElement as _,
//!     Render, Size, button, text,
//! };
//!
//! struct Counter(u32);
//!
//! impl Render for Counter {
//!     fn render(&mut self, cx: &mut Context<'_, Self>) -> impl IntoElement {
//!         button("add", "Add one")
//!             .on_click(cx.listener(|this, _: &ClickEvent, cx| {
//!                 this.0 += 1;
//!                 cx.notify();
//!             }))
//!             .child(text(format!("Clicked: {}", self.0)))
//!     }
//! }
//!
//! let mut harness = Harness::new(Size::new(300.0, 100.0), 2.0);
//! let counter = harness.cx.new_entity(|_| Counter(0));
//! harness.cx.set_root(counter.clone());
//! harness.settle();
//! harness.click("Add one");
//! assert_eq!(counter.read(&harness.cx).0, 1);
//! ```
//!
//! The crates below are re-exported, so an application needs only this one: [`scene`] for drawing by hand, [`fonts`]
//! for measuring and shaping text, and [`render`] for pictures without a window.

#![warn(clippy::panic, clippy::expect_used)]

mod app;
mod div;
mod element;
mod entity;
mod event;
mod executor;
mod frame;
#[cfg(not(target_family = "wasm"))]
mod harness;
mod keymap;
mod layout;
mod list;
mod menu;
mod motion;
mod overlay;
mod platform;
mod primitives;
mod scroll;
mod shell;
mod style;
mod text;
mod text_edit;
mod text_field;
mod tooltip;
mod window;

pub use app::{App, Context, PathPrompt, PlatformRequest};
pub use div::{Div, InteractiveElement, div};
pub use element::{AnyElement, Element, ElementId, GlobalId, IntoElement, ParentElement, Render};
pub use entity::{Entity, EntityId, WeakEntity};
pub use event::{
    ClickEvent, CursorStyle, DragEvent, DragPhase, KeyEvent, Modifiers, MouseButton, MouseEvent, PinchEvent,
    ScrollEvent, TextInput,
};
pub use executor::{Sender, Task};
pub use frame::{AccessNode, Role};
#[cfg(not(target_family = "wasm"))]
pub use harness::Harness;
pub use keymap::{Action, KeyBinding, Keystroke};
pub use list::{List, list};
pub use menu::{Menu, MenuDismissed, MenuItem, MenuStyle};
pub use motion::Motion;
pub use overlay::{Overlay, Placement};
pub use primitives::{button, checkbox, slider, splitter, tab, toggle};
pub use scroll::ScrollHandle;
#[cfg(not(target_family = "wasm"))]
pub use shell::run;
#[cfg(target_family = "wasm")]
pub use shell::run_in_canvas;
pub use shell::{ShellError, WindowOptions};
pub use style::{BoxShadow, LayoutStyled, Styled, TextProps, Visual};
pub use text::{Canvas, Icon, Picture, Text, canvas, icon, picture, text, turning_icon};
pub use text_edit::{next_boundary, next_word, previous_boundary, previous_word, word_at};
pub use text_field::{TextField, TextFieldEvent, TextFieldStyle, text_field};
pub use window::FocusHandle;
pub use wui_render as render;
pub use wui_scene as scene;
pub use wui_scene::{Color, Point, Rect, Size};
pub use wui_text as fonts;

/// Cheaply clonable text.
pub type SharedString = std::sync::Arc<str>;
