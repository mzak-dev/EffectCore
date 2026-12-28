use std::sync::Arc;
use std::time::Duration;

use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{self, LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, MouseScrollDelta, Touch, TouchPhase, WindowEvent};
#[cfg(not(target_family = "wasm"))]
use winit::event_loop::EventLoop;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, ResizeDirection, Window, WindowId};
use wui_render::{Gpu, Renderer, WindowSurface};
use wui_scene::{PhysicalSize, Point, ScaleFactor, Size};

use crate::app::{App, PathPrompt, PlatformRequest};
use crate::event::{CursorStyle, KeyEvent, Modifiers, MouseButton, TextInput};
use crate::platform::is_mac;

mod access;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_family = "wasm")]
mod web;

#[cfg(target_family = "wasm")]
pub use web::run_in_canvas;

/// Distance scrolled per step of a mouse wheel.
const WHEEL_STEP: f32 = 48.0;
/// Width of the border that resizes a window without a frame of the system.
const RESIZE_BORDER: f32 = 5.0;
/// How long a frame for a new size of the window may wait for the screen.
const RESIZE_PATIENCE: Duration = Duration::from_millis(20);

/// Why the window could not be opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ShellError {
    /// The connection to the window system failed.
    #[error("the window system is not available")]
    EventLoop(#[from] winit::error::EventLoopError),
    /// The window could not be created.
    #[error("the window could not be created")]
    Window(#[from] winit::error::OsError),
    /// The window cannot be drawn into.
    #[error(transparent)]
    Render(#[from] wui_render::Error),
}

/// How the window looks when it opens.
#[derive(Debug, Clone)]
pub struct WindowOptions {
    /// Title for the window list; not drawn in the window.
    pub title: String,
    /// Size of the content.
    pub size: Size,
    /// Smallest size the user can choose.
    pub min_size: Size,
}

/// Reaches the event loop from other threads.
#[derive(Debug)]
enum Message {
    /// Results of background work are ready.
    Wake,
    /// Assistive technology wants something.
    Access(accesskit_winit::Event),
    /// The graphics of the canvas are ready, or failed to open.
    #[cfg(target_family = "wasm")]
    Opened,
    /// The user pasted this.
    #[cfg(target_family = "wasm")]
    Pasted(String),
}

impl From<accesskit_winit::Event> for Message {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Access(event)
    }
}

struct Graphics {
    window: Arc<Window>,
    access: accesskit_winit::Adapter,
    gpu: Gpu,
    surface: WindowSurface,
    renderer: Renderer,
    shown: bool,
}

struct Shell {
    cx: App,
    proxy: EventLoopProxy<Message>,
    options: WindowOptions,
    #[cfg(target_family = "wasm")]
    page: web::Page,
    setup: Option<Box<dyn FnOnce(&mut App)>>,
    graphics: Option<Graphics>,
    modifiers: Modifiers,
    /// Whether the left button went down with Control held, which counts as the right button.
    is_control_click: bool,
    pointer: Point,
    cursor: CursorStyle,
    /// The border of the window under the mouse, where a press resizes it.
    border: Option<ResizeDirection>,
    ime_allowed: bool,
    #[cfg(not(target_family = "wasm"))]
    failure: Option<ShellError>,
}

#[cfg(not(target_family = "wasm"))]
/// Opens a window and runs the application until it quits.
///
/// `setup` runs once when the window exists; it should call [`App::set_root`].
///
/// # Errors
///
/// Returns a [`ShellError`] when the window cannot be opened.
pub fn run(cx: App, options: WindowOptions, setup: impl FnOnce(&mut App) + 'static) -> Result<(), ShellError> {
    let mut builder = EventLoop::<Message>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        // The default menu quits without asking about unsaved work.
        builder.with_default_menu(false);
    }
    let event_loop = builder.build()?;
    let proxy = event_loop.create_proxy();
    let mut shell = Shell {
        cx,
        proxy: proxy.clone(),
        options,
        setup: Some(Box::new(setup)),
        graphics: None,
        modifiers: Modifiers::default(),
        is_control_click: false,
        pointer: Point::default(),
        cursor: CursorStyle::Default,
        border: None,
        ime_allowed: false,
        failure: None,
    };
    shell.cx.set_waker(move || {
        // Fails only while the app is closing, when nobody waits for the message anymore.
        let _ = proxy.send_event(Message::Wake);
    });
    event_loop.run_app(&mut shell)?;
    shell.failure.map_or(Ok(()), Err)
}

/// Size of the part of the window that can be seen, in physical pixels.
///
/// On Windows the content of a window without decorations but with a shadow starts one row below its upper edge and
/// ends one row below its lower one. The system squeezes a surface with that row into the window, which blurs
/// everything.
fn visible_size(window: &Window) -> dpi::PhysicalSize<u32> {
    #[cfg_attr(not(windows), expect(unused_mut, reason = "only Windows needs a correction"))]
    let mut size = window.inner_size();
    #[cfg(windows)]
    if let (Ok(inner), Ok(outer)) = (window.inner_position(), window.outer_position()) {
        let frame = window.outer_size();
        size.width = visible_length(inner.x, size.width, outer.x, frame.width);
        size.height = visible_length(inner.y, size.height, outer.y, frame.height);
    }
    size
}

/// Length of the content up to the end of the window.
#[cfg(windows)]
fn visible_length(content: i32, length: u32, window: i32, window_length: u32) -> u32 {
    let end = i64::from(window) + i64::from(window_length);
    let room = u32::try_from(end - i64::from(content)).unwrap_or(0);
    // A window that is just being made or is minimized has no useful place.
    if room == 0 { length } else { length.min(room) }
}

impl Shell {
    #[cfg(not(target_family = "wasm"))]
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<Graphics, ShellError> {
        let size = |size: Size| LogicalSize::new(f64::from(size.width), f64::from(size.height));
        let attributes = Window::default_attributes()
            .with_title(self.options.title.clone())
            .with_inner_size(size(self.options.size))
            .with_min_inner_size(size(self.options.min_size))
            .with_visible(false);
        #[cfg(target_os = "macos")]
        let attributes = {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attributes
                .with_titlebar_transparent(true)
                .with_title_hidden(true)
                .with_fullsize_content_view(true)
        };
        // The application draws the title bar and its buttons.
        #[cfg(not(target_os = "macos"))]
        let attributes = attributes.with_decorations(false);
        #[cfg(windows)]
        let attributes = {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes.with_undecorated_shadow(true)
        };
        let window = Arc::new(event_loop.create_window(attributes)?);
        #[cfg(target_os = "macos")]
        macos::use_tall_title_bar(&window);
        // Has to exist before the window is shown.
        let access = accesskit_winit::Adapter::with_event_loop_proxy(event_loop, &window, self.proxy.clone());
        let physical = visible_size(&window);
        let (gpu, mut surface) = Gpu::for_window(Arc::clone(&window), physical.width, physical.height)?;
        let proxy = self.proxy.clone();
        surface.set_waker(move || {
            // Fails only while the app is closing.
            let _ = proxy.send_event(Message::Wake);
        });
        let renderer = Renderer::new(&gpu, surface.format());
        Ok(Graphics {
            window,
            access,
            gpu,
            surface,
            renderer,
            shown: false,
        })
    }

    fn resized(&mut self) {
        let Some(graphics) = &mut self.graphics else { return };
        let physical = visible_size(&graphics.window);
        #[expect(clippy::cast_possible_truncation, reason = "scale factors are small numbers")]
        let scale = ScaleFactor(graphics.window.scale_factor() as f32);
        graphics.surface.resize(&graphics.gpu, physical.width, physical.height);
        let size = PhysicalSize::new(physical.width, physical.height).to_logical(scale);
        self.cx.set_window_maximized(graphics.window.is_maximized());
        self.cx.resize(size, scale);
    }

    /// Finds the border of the window under the mouse and shows that it can be moved.
    fn find_border(&mut self) {
        let Some(graphics) = &self.graphics else { return };
        let can_resize = !cfg!(any(target_os = "macos", target_family = "wasm")) && !graphics.window.is_maximized();
        let border = can_resize
            .then(|| border_at(self.pointer, self.cx.window_size()))
            .flatten();
        if border != self.border {
            self.border = border;
            let icon = border.map_or_else(|| cursor_icon(self.cursor), CursorIcon::from);
            graphics.window.set_cursor(icon);
        }
    }

    /// A finger does what the left button of the mouse does.
    fn touch(&mut self, touch: &Touch) {
        let scale = f64::from(self.cx.scale().0);
        #[expect(clippy::cast_possible_truncation, reason = "window coordinates are small")]
        let pointer = Point::new((touch.location.x / scale) as f32, (touch.location.y / scale) as f32);
        self.pointer = pointer;
        match touch.phase {
            TouchPhase::Started => {
                self.cx.mouse_move(pointer, self.modifiers);
                self.cx.mouse_down(MouseButton::Left, pointer, self.modifiers);
            }
            TouchPhase::Moved => self.cx.mouse_move(pointer, self.modifiers),
            TouchPhase::Ended => {
                self.cx.mouse_up(MouseButton::Left, pointer, self.modifiers);
                self.cx.mouse_leave();
            }
            TouchPhase::Cancelled => {
                // Outside of the window, so that nothing is clicked.
                let outside = Point::new(-1.0, -1.0);
                self.cx.mouse_up(MouseButton::Left, outside, self.modifiers);
                self.cx.mouse_leave();
            }
        }
    }

    /// Lets the Tab key go on in the page around the canvas.
    #[cfg_attr(
        not(target_family = "wasm"),
        expect(clippy::unused_self, reason = "a window is not in a page")
    )]
    fn leave_page(&self) {
        #[cfg(target_family = "wasm")]
        self.page.leave();
    }

    /// Draws a frame, unless the system has no room for it within the given time; `finish` tries again then.
    fn draw(&mut self, patience: Duration) {
        let Some(graphics) = &mut self.graphics else { return };
        // A window that is not visible yet is never asked to draw again.
        if !graphics.surface.is_ready(patience) && graphics.shown {
            self.cx.refresh();
            return;
        }
        let scene = self.cx.draw();
        let window = Arc::clone(&graphics.window);
        let drawn = graphics
            .renderer
            .draw_to_window(&graphics.gpu, &graphics.surface, &scene, || window.pre_present_notify());
        if !graphics.shown {
            graphics.shown = true;
            // A page keeps its focus and does not jump to the canvas.
            #[cfg(not(target_family = "wasm"))]
            {
                graphics.window.set_visible(true);
                graphics.window.focus_window();
            }
            // The surface may refuse frames while the window is hidden.
            self.cx.refresh();
        } else if drawn.is_none() {
            tracing::debug!("frame skipped because the window is not visible");
        }

        graphics
            .access
            .update_if_active(|| access::tree(&self.cx, &self.options.title));

        // The method has to be told about text fields and where their caret is.
        let caret = self.cx.input_caret();
        if self.ime_allowed != caret.is_some() {
            self.ime_allowed = caret.is_some();
            graphics.window.set_ime_allowed(self.ime_allowed);
        }
        if let Some(caret) = caret {
            graphics.window.set_ime_cursor_area(
                LogicalPosition::new(f64::from(caret.x), f64::from(caret.y)),
                LogicalSize::new(f64::from(caret.width.max(1.0)), f64::from(caret.height)),
            );
        }
        let cursor = self.cx.cursor();
        if cursor != self.cursor {
            self.cursor = cursor;
            if self.border.is_none() {
                graphics.window.set_cursor(cursor_icon(cursor));
            }
        }
    }

    /// Starts the application in the open window.
    fn start(&mut self, graphics: Graphics, event_loop: &ActiveEventLoop) {
        self.graphics = Some(graphics);
        self.resized();
        self.read_reduced_motion();
        if let Some(setup) = self.setup.take() {
            setup(&mut self.cx);
        }
        self.draw(RESIZE_PATIENCE);
        self.finish(event_loop);
    }

    #[cfg_attr(
        not(any(target_os = "macos", target_family = "wasm")),
        expect(clippy::unused_self, reason = "other systems are not asked yet")
    )]
    fn read_reduced_motion(&mut self) {
        #[cfg(target_os = "macos")]
        self.cx.set_reduced_motion(macos::reduces_motion());
        #[cfg(target_family = "wasm")]
        self.cx.set_reduced_motion(web::reduces_motion());
    }

    /// Carries out requests and schedules the next frame. Runs after every batch of events.
    fn finish(&mut self, event_loop: &ActiveEventLoop) {
        for request in self.cx.take_requests() {
            let Some(graphics) = &self.graphics else { return };
            match request {
                PlatformRequest::MoveWindow => {
                    if let Err(error) = graphics.window.drag_window() {
                        tracing::debug!(%error, "the window cannot be moved");
                    }
                }
                PlatformRequest::ToggleMaximize => graphics.window.set_maximized(!graphics.window.is_maximized()),
                PlatformRequest::SetFullScreen(fill) => {
                    let full_screen = fill.then_some(winit::window::Fullscreen::Borderless(None));
                    graphics.window.set_fullscreen(full_screen);
                }
                PlatformRequest::Minimize => graphics.window.set_minimized(true),
                PlatformRequest::Attention => {
                    let kind = winit::window::UserAttentionType::Informational;
                    graphics.window.request_user_attention(Some(kind));
                }
                PlatformRequest::Hide => {
                    #[cfg(target_os = "macos")]
                    {
                        use winit::platform::macos::ActiveEventLoopExtMacOS;
                        event_loop.hide_application();
                    }
                }
                PlatformRequest::SetTitle(title) => graphics.window.set_title(&title),
                PlatformRequest::Prompt(prompt) => self.prompt(prompt),
                PlatformRequest::Quit => event_loop.exit(),
            }
        }
        #[cfg(target_family = "wasm")]
        self.page.set_takes_scroll(self.cx.takes_scroll());
        if self.cx.needs_frame()
            && let Some(graphics) = &self.graphics
            // Otherwise the surface wakes this thread when it is.
            && graphics.surface.is_ready(Duration::ZERO)
        {
            graphics.window.request_redraw();
        }
        event_loop.set_control_flow(match self.cx.next_timer() {
            Some(due) => ControlFlow::WaitUntil(due),
            None => ControlFlow::Wait,
        });
    }

    #[cfg(target_family = "wasm")]
    fn prompt(&mut self, prompt: PathPrompt) {
        tracing::warn!("a browser has no paths to choose");
        (prompt.callback)(None, &mut self.cx);
        self.cx.flush();
    }

    #[cfg(not(target_family = "wasm"))]
    fn prompt(&mut self, prompt: PathPrompt) {
        let mut dialog = rfd::AsyncFileDialog::new();
        if let Some(directory) = &prompt.directory {
            dialog = dialog.set_directory(directory);
        }
        if let Some(name) = &prompt.save_as {
            dialog = dialog.set_file_name(name);
        }
        // The dialog has to be created on this thread; waiting for the answer happens elsewhere.
        let answer: std::pin::Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>> =
            match (prompt.save_as.is_some(), prompt.folder) {
                (true, _) => Box::pin(dialog.save_file()),
                (false, true) => Box::pin(dialog.pick_folder()),
                (false, false) => Box::pin(dialog.pick_file()),
            };
        let callback = prompt.callback;
        self.cx
            .spawn(
                move || pollster::block_on(answer).map(|file| file.path().to_owned()),
                callback,
            )
            .detach();
    }
}

impl ApplicationHandler<Message> for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.graphics.is_some() {
            return;
        }
        #[cfg(target_family = "wasm")]
        self.open_canvas(event_loop);
        #[cfg(not(target_family = "wasm"))]
        match self.open(event_loop) {
            Ok(graphics) => self.start(graphics, event_loop),
            Err(error) => {
                self.failure = Some(error);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, message: Message) {
        match message {
            Message::Wake => self.cx.poll(),
            Message::Access(event) => match event.window_event {
                // The next frame brings the whole tree.
                accesskit_winit::WindowEvent::InitialTreeRequested => self.cx.refresh(),
                accesskit_winit::WindowEvent::ActionRequested(request) => access::perform(&mut self.cx, &request),
                accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
            },
            #[cfg(target_family = "wasm")]
            Message::Opened => return self.canvas_opened(event_loop),
            #[cfg(target_family = "wasm")]
            Message::Pasted(text) => {
                self.cx.receive_clipboard(text);
                self.cx.key_down(&web::paste_key());
                self.cx.key_up("v");
            }
        }
        self.finish(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.cx.next_timer().is_some_and(|due| due <= Instant::now()) {
            self.cx.run_timers();
        }
        self.finish(event_loop);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.cx.run_quit_listeners();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let Some(graphics) = &mut self.graphics {
            graphics.access.process_event(&graphics.window, &event);
        }
        match event {
            WindowEvent::CloseRequested => {
                if !self.cx.dispatch(App::CLOSE_WINDOW) {
                    event_loop.exit();
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.resized();
                // Drawing right away keeps the content attached to the edge while resizing.
                self.draw(RESIZE_PATIENCE);
            }
            WindowEvent::Focused(active) => {
                // The setting may have been changed while another application was in front.
                self.read_reduced_motion();
                self.cx.set_window_active(active);
            }
            WindowEvent::RedrawRequested => self.draw(Duration::ZERO),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = convert_modifiers(modifiers.state());
                self.cx.modifiers_changed(self.modifiers);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = f64::from(self.cx.scale().0);
                #[expect(clippy::cast_possible_truncation, reason = "window coordinates are small")]
                let pointer = Point::new((position.x / scale) as f32, (position.y / scale) as f32);
                self.pointer = pointer;
                self.find_border();
                self.cx.mouse_move(pointer, self.modifiers);
            }
            WindowEvent::CursorLeft { .. } => self.cx.mouse_leave(),
            WindowEvent::Touch(touch) => self.touch(&touch),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Left,
                ..
            } if let Some(border) = self.border => {
                if let Some(graphics) = &self.graphics
                    && let Err(error) = graphics.window.drag_resize_window(border)
                {
                    tracing::debug!(%error, "the window cannot be resized");
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == winit::event::MouseButton::Left && state == ElementState::Pressed {
                    self.is_control_click = is_mac() && self.modifiers.control;
                }
                let button = match button {
                    // Stays the right button when Control is released before the button.
                    winit::event::MouseButton::Left if self.is_control_click => MouseButton::Right,
                    winit::event::MouseButton::Left => MouseButton::Left,
                    winit::event::MouseButton::Right => MouseButton::Right,
                    winit::event::MouseButton::Middle => MouseButton::Middle,
                    _ => return,
                };
                match state {
                    ElementState::Pressed => self.cx.mouse_down(button, self.pointer, self.modifiers),
                    ElementState::Released => self.cx.mouse_up(button, self.pointer, self.modifiers),
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (delta, precise) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (Point::new(x * WHEEL_STEP, y * WHEEL_STEP), false),
                    #[expect(clippy::cast_possible_truncation, reason = "scroll distances are small")]
                    MouseScrollDelta::PixelDelta(distance) => {
                        let scale = f64::from(self.cx.scale().0);
                        (
                            Point::new((distance.x / scale) as f32, (distance.y / scale) as f32),
                            true,
                        )
                    }
                };
                self.cx.scroll(delta, self.pointer, precise, self.modifiers);
            }
            WindowEvent::PinchGesture { delta, .. } => {
                #[expect(clippy::cast_possible_truncation, reason = "a small relative change")]
                self.cx.pinch(delta as f32, self.pointer);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let Some(key) = convert_key(&plain_key(&event)) {
                    // The page sends the text when the browser allows it to be read.
                    if cfg!(target_family = "wasm") && self.modifiers.command && key == "v" {
                        return;
                    }
                    let is_escape = key == "escape";
                    let handled = self.cx.key_down(&KeyEvent {
                        key,
                        modifiers: self.modifiers,
                        text: event.text.as_ref().map(ToString::to_string),
                        repeat: event.repeat,
                    });
                    if cfg!(target_family = "wasm") && is_escape && !handled {
                        self.leave_page();
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let Some(key) = convert_key(&plain_key(&event)) {
                    self.cx.key_up(&key);
                }
            }
            WindowEvent::DroppedFile(path) => self.cx.drop_file(&path),
            WindowEvent::Ime(ime) => match ime {
                Ime::Commit(text) => self.cx.text_input(TextInput::Commit(text)),
                Ime::Preedit(text, cursor) => self.cx.text_input(TextInput::Preedit {
                    text,
                    cursor: cursor.map(|(start, end)| start..end),
                }),
                Ime::Enabled | Ime::Disabled => {}
            },
            _ => {}
        }
        self.finish(event_loop);
    }
}

/// The key without the modifiers that change its character, where the system tells it.
fn plain_key(event: &winit::event::KeyEvent) -> Key {
    #[cfg(not(target_family = "wasm"))]
    {
        use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
        event.key_without_modifiers()
    }
    #[cfg(target_family = "wasm")]
    event.logical_key.clone()
}

/// The border at a place of a window, if any.
fn border_at(pointer: Point, size: Size) -> Option<ResizeDirection> {
    let (left, right) = (pointer.x < RESIZE_BORDER, pointer.x >= size.width - RESIZE_BORDER);
    let (top, bottom) = (pointer.y < RESIZE_BORDER, pointer.y >= size.height - RESIZE_BORDER);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (true, _, _, true) => ResizeDirection::SouthWest,
        (_, true, true, _) => ResizeDirection::NorthEast,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::West,
        (_, true, ..) => ResizeDirection::East,
        (_, _, true, _) => ResizeDirection::North,
        (.., true) => ResizeDirection::South,
        _ => return None,
    })
}

fn convert_modifiers(state: ModifiersState) -> Modifiers {
    let (command, control) = if is_mac() {
        (state.super_key(), state.control_key())
    } else {
        (state.control_key(), state.super_key())
    };
    Modifiers {
        command,
        control,
        alt: state.alt_key(),
        shift: state.shift_key(),
    }
}

fn convert_key(key: &Key) -> Option<String> {
    let name = match key {
        Key::Character(text) => return Some(text.to_lowercase()),
        Key::Named(named) => match named {
            NamedKey::Enter => "enter",
            NamedKey::Escape => "escape",
            NamedKey::Tab => "tab",
            NamedKey::Space => "space",
            NamedKey::Backspace => "backspace",
            NamedKey::Delete => "delete",
            NamedKey::ArrowUp => "up",
            NamedKey::ArrowDown => "down",
            NamedKey::ArrowLeft => "left",
            NamedKey::ArrowRight => "right",
            NamedKey::Home => "home",
            NamedKey::End => "end",
            NamedKey::PageUp => "pageup",
            NamedKey::PageDown => "pagedown",
            NamedKey::F1 => "f1",
            NamedKey::F2 => "f2",
            NamedKey::F3 => "f3",
            NamedKey::F4 => "f4",
            NamedKey::F5 => "f5",
            NamedKey::F6 => "f6",
            NamedKey::F7 => "f7",
            NamedKey::F8 => "f8",
            NamedKey::F9 => "f9",
            NamedKey::F10 => "f10",
            NamedKey::F11 => "f11",
            NamedKey::F12 => "f12",
            _ => return None,
        },
        _ => return None,
    };
    Some(name.to_owned())
}

fn cursor_icon(cursor: CursorStyle) -> CursorIcon {
    match cursor {
        CursorStyle::Default => CursorIcon::Default,
        CursorStyle::Pointer => CursorIcon::Pointer,
        CursorStyle::Text => CursorIcon::Text,
        CursorStyle::Crosshair => CursorIcon::Crosshair,
        CursorStyle::Grab => CursorIcon::Grab,
        CursorStyle::Grabbing => CursorIcon::Grabbing,
        CursorStyle::Move => CursorIcon::Move,
        CursorStyle::ResizeHorizontal => CursorIcon::EwResize,
        CursorStyle::ResizeVertical => CursorIcon::NsResize,
        CursorStyle::ResizeDiagonal => CursorIcon::NwseResize,
        CursorStyle::ResizeAntidiagonal => CursorIcon::NeswResize,
        CursorStyle::NotAllowed => CursorIcon::NotAllowed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn content_ends_with_its_window() {
        assert_eq!(visible_length(105, 840, 104, 840), 839);
        assert_eq!(visible_length(104, 1400, 104, 1400), 1400);
        assert_eq!(visible_length(0, 1032, -8, 1048), 1032, "a maximized window");
        assert_eq!(visible_length(0, 40, -32000, 28), 40, "a minimized window");
    }

    #[test]
    fn borders_and_corners_resize_the_window() {
        let at = |x, y| border_at(Point::new(x, y), Size::new(100.0, 80.0));
        assert_eq!(at(50.0, 40.0), None);
        assert_eq!(at(1.0, 40.0), Some(ResizeDirection::West));
        assert_eq!(at(50.0, 79.0), Some(ResizeDirection::South));
        assert_eq!(at(99.0, 1.0), Some(ResizeDirection::NorthEast));
        assert_eq!(at(1.0, 79.0), Some(ResizeDirection::SouthWest));
    }
}
