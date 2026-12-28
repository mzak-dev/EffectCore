//! Runs an application in a canvas of a web page.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{ClipboardEvent, FocusOptions, HtmlCanvasElement, KeyboardEvent, WheelEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys};
use winit::window::Window;
use wui_render::{Gpu, Renderer};
use wui_scene::{Point, Size};

use super::{Graphics, Message, Shell, ShellError, WindowOptions};
use crate::app::App;
use crate::event::{CursorStyle, KeyEvent, Modifiers};
use crate::platform::is_mac;

/// The canvas and what the page around it has to know.
pub(super) struct Page {
    canvas: HtmlCanvasElement,
    takes_scroll: Rc<Cell<bool>>,
    opened: Rc<RefCell<Option<Result<Graphics, ShellError>>>>,
    on_failure: Option<Box<dyn FnOnce(ShellError)>>,
}

impl Page {
    fn new(canvas: HtmlCanvasElement, on_failure: Box<dyn FnOnce(ShellError)>) -> Self {
        Self {
            canvas,
            takes_scroll: Rc::new(Cell::new(false)),
            opened: Rc::new(RefCell::new(None)),
            on_failure: Some(on_failure),
        }
    }

    /// While nothing in the canvas scrolls, the wheel moves the page.
    pub(super) fn set_takes_scroll(&self, takes_scroll: bool) {
        self.takes_scroll.set(takes_scroll);
    }

    pub(super) fn leave(&self) {
        if let Err(error) = self.canvas.blur() {
            tracing::debug!(?error, "the canvas kept the focus");
        }
    }

    /// Decides which events the browser may still handle itself.
    fn listen(&self, proxy: &EventLoopProxy<Message>) {
        let canvas = &self.canvas;
        listen(canvas, "keydown", |event: &KeyboardEvent| {
            if !is_for_browser(event) {
                event.prevent_default();
            }
        });
        let takes_scroll = Rc::clone(&self.takes_scroll);
        listen(canvas, "wheel", move |event: &WheelEvent| {
            if takes_scroll.get() {
                event.prevent_default();
            }
        });
        listen(canvas, "contextmenu", web_sys::Event::prevent_default);
        let focused = canvas.clone();
        listen(canvas, "pointerdown", move |_: &web_sys::Event| {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            if let Err(error) = focused.focus_with_options(&options) {
                tracing::debug!(?error, "the canvas cannot be focused");
            }
        });
        let proxy = proxy.clone();
        listen(canvas, "paste", move |event: &ClipboardEvent| {
            let text = event.clipboard_data().and_then(|data| data.get_data("text/plain").ok());
            if let Some(text) = text {
                event.prevent_default();
                // Fails only while the application is closing.
                let _ = proxy.send_event(Message::Pasted(text));
            }
        });
    }
}

/// Adds a listener for as long as the canvas exists.
fn listen<E: JsCast + 'static>(canvas: &HtmlCanvasElement, name: &str, listener: impl Fn(&E) + 'static) {
    let listener = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
        listener(event.unchecked_ref());
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_passive(false);
    let function = listener.into_js_value();
    if let Err(error) =
        canvas.add_event_listener_with_callback_and_add_event_listener_options(name, function.unchecked_ref(), &options)
    {
        tracing::error!(?error, name, "the canvas cannot be listened to");
    }
}

/// Reloading, zooming, changing tabs and the like. Pasting too, or the text would never arrive.
fn is_for_browser(event: &KeyboardEvent) -> bool {
    let key = event.key().to_lowercase();
    let command = if is_mac() { event.meta_key() } else { event.ctrl_key() };
    if command {
        return !matches!(
            key.as_str(),
            "a" | "c"
                | "x"
                | "z"
                | "b"
                | "i"
                | "arrowleft"
                | "arrowright"
                | "arrowup"
                | "arrowdown"
                | "backspace"
                | "enter"
        );
    }
    let is_function = key.len() > 1 && key.strip_prefix('f').is_some_and(|number| number.parse::<u8>().is_ok());
    is_function || event.meta_key()
}

/// The key press that pastes.
pub(super) fn paste_key() -> KeyEvent {
    KeyEvent {
        key: "v".to_owned(),
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        text: None,
        repeat: false,
    }
}

/// Whether the user asked for less movement.
pub(super) fn reduces_motion() -> bool {
    let query = web_sys::window().and_then(|window| window.match_media("(prefers-reduced-motion: reduce)").ok()?);
    query.is_some_and(|query| query.matches())
}

/// Runs an application in a canvas of a web page and returns at once. The canvas takes its size from the style of the
/// page.
///
/// `setup` runs once when the graphics are ready; it should call [`App::set_root`]. When the browser has no WebGPU,
/// `on_failure` gets the reason instead.
///
/// # Errors
///
/// Returns a [`ShellError`] when another application is already starting.
pub fn run_in_canvas(
    canvas: HtmlCanvasElement,
    cx: App,
    setup: impl FnOnce(&mut App) + 'static,
    on_failure: impl FnOnce(ShellError) + 'static,
) -> Result<(), ShellError> {
    let event_loop = EventLoop::<Message>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let page = Page::new(canvas, Box::new(on_failure));
    page.listen(&proxy);
    let shell = Shell {
        cx,
        proxy: proxy.clone(),
        options: WindowOptions {
            title: String::new(),
            size: Size::default(),
            min_size: Size::default(),
        },
        page,
        setup: Some(Box::new(setup)),
        graphics: None,
        modifiers: Modifiers::default(),
        is_control_click: false,
        pointer: Point::default(),
        cursor: CursorStyle::Default,
        border: None,
        ime_allowed: false,
    };
    shell.cx.set_waker(move || {
        // Fails only while the application is closing.
        let _ = proxy.send_event(Message::Wake);
    });
    event_loop.spawn_app(shell);
    Ok(())
}

impl Shell {
    /// Asks for the graphics; [`Message::Opened`] tells when the answer is there.
    pub(super) fn open_canvas(&mut self, event_loop: &ActiveEventLoop) {
        let attributes = Window::default_attributes()
            .with_canvas(Some(self.page.canvas.clone()))
            // The focus belongs to the page until somebody goes to the canvas.
            .with_active(false)
            .with_prevent_default(false);
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => return self.fail(error.into()),
        };
        let access = accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, self.proxy.clone());
        let (proxy, opened) = (self.proxy.clone(), Rc::clone(&self.page.opened));
        wasm_bindgen_futures::spawn_local(async move {
            let size = window.inner_size();
            let result = Gpu::open_window(Arc::clone(&window), size.width, size.height).await;
            let result = result.map(|(gpu, surface)| Graphics {
                window,
                access,
                renderer: Renderer::new(&gpu, surface.format()),
                gpu,
                surface,
                shown: false,
            });
            opened.replace(Some(result.map_err(ShellError::from)));
            // Fails only while the application is closing.
            let _ = proxy.send_event(Message::Opened);
        });
    }

    pub(super) fn canvas_opened(&mut self, event_loop: &ActiveEventLoop) {
        let opened = self.page.opened.take();
        match opened {
            Some(Ok(graphics)) => self.start(graphics, event_loop),
            Some(Err(error)) => {
                self.fail(error);
                event_loop.exit();
            }
            None => {}
        }
    }

    fn fail(&mut self, error: ShellError) {
        tracing::error!(%error, "the canvas cannot be used");
        if let Some(on_failure) = self.page.on_failure.take() {
            on_failure(error);
        }
    }
}
