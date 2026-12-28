use std::path::Path;

use web_time::{Duration, Instant};
use wui_render::{Gpu, Renderer, Snapshot};
use wui_scene::{Point, Rect, ScaleFactor, Scene, Size};

use crate::app::App;
use crate::event::{KeyEvent, Modifiers, MouseButton, TextInput};
use crate::frame::{AccessNode, Role};
use crate::keymap::Keystroke;

/// Time one frame takes in the simulated clock.
const FRAME: Duration = Duration::from_millis(16);

/// Runs an application without a window: sends input, waits for work to finish and takes pictures.
#[derive(Debug)]
pub struct Harness {
    /// The application.
    pub cx: App,
    scene: Scene,
    graphics: Option<(Gpu, Renderer)>,
}

impl Harness {
    /// Creates an isolated application with a window of the given size.
    pub fn new(size: Size, scale: f32) -> Self {
        let mut cx = App::isolated();
        cx.resize(size, ScaleFactor(scale));
        Self {
            scene: cx.draw(),
            cx,
            graphics: None,
        }
    }

    /// Changes the size of the window.
    pub fn resize(&mut self, size: Size) {
        let scale = self.cx.scale();
        self.cx.resize(size, scale);
    }

    /// Draws frames until nothing changes anymore, letting animations and background work finish.
    pub fn settle(&mut self) {
        let started = Instant::now();
        for _ in 0..2000 {
            self.cx.poll();
            if self.cx.needs_frame() {
                self.scene = self.cx.draw();
                self.cx.advance_clock(FRAME);
            } else if self.cx.is_busy() && started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(1));
            } else {
                return;
            }
        }
        tracing::warn!("the application did not come to rest");
    }

    /// Lets simulated time pass while drawing frames.
    pub fn wait(&mut self, duration: Duration) {
        let mut left = duration;
        while !left.is_zero() {
            let step = left.min(FRAME);
            self.cx.advance_clock(step);
            self.cx.poll();
            if self.cx.needs_frame() {
                self.scene = self.cx.draw();
            }
            left -= step;
        }
        self.settle();
    }

    /// Lets simulated time pass and draws a single frame, to look at something while it moves.
    pub fn step(&mut self, duration: Duration) {
        self.cx.advance_clock(duration);
        self.cx.poll();
        self.scene = self.cx.draw();
    }

    /// Waits in real time until `condition` holds, for work done by other processes; returns whether it did.
    pub fn wait_until(&mut self, timeout: Duration, mut condition: impl FnMut(&mut App) -> bool) -> bool {
        let started = Instant::now();
        loop {
            self.settle();
            if condition(&mut self.cx) {
                return true;
            }
            if started.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
            self.cx.advance_clock(Duration::from_millis(5));
        }
    }

    /// The first enabled element whose accessible name is `label`, or otherwise starts with it.
    pub fn find(&self, label: &str) -> Option<AccessNode> {
        let nodes = self.cx.access_nodes().iter();
        let nodes = nodes.rev().filter(|node| node.role != Role::Text);
        nodes
            .clone()
            .find(|node| &*node.label == label)
            .or_else(|| nodes.clone().find(|node| node.label.starts_with(label)))
            .cloned()
    }

    /// Clicks the element with an accessible name; returns whether it exists.
    pub fn click(&mut self, label: &str) -> bool {
        let Some(node) = self.find(label) else {
            tracing::warn!(label, "nothing to click");
            return false;
        };
        self.click_at(node.bounds.center());
        true
    }

    /// Clicks at a position.
    pub fn click_at(&mut self, position: Point) {
        self.click_with(MouseButton::Left, position, Modifiers::default());
    }

    /// Clicks with any button and modifiers.
    pub fn click_with(&mut self, button: MouseButton, position: Point, modifiers: Modifiers) {
        self.cx.mouse_move(position, modifiers);
        self.cx.mouse_down(button, position, modifiers);
        self.settle();
        self.cx.mouse_up(button, position, modifiers);
        self.settle();
    }

    /// Moves the mouse.
    pub fn hover(&mut self, position: Point) {
        self.cx.mouse_move(position, Modifiers::default());
        self.settle();
    }

    /// Presses the left button at one point and releases it at another.
    pub fn drag(&mut self, from: Point, to: Point) {
        self.drag_with(MouseButton::Left, from, to);
    }

    /// Presses any button at one point and releases it at another.
    pub fn drag_with(&mut self, button: MouseButton, from: Point, to: Point) {
        let none = Modifiers::default();
        self.cx.mouse_move(from, none);
        self.cx.mouse_down(button, from, none);
        self.settle();
        for step in 1..=5_u8 {
            let share = f32::from(step) / 5.0;
            let position = Point::new(from.x + (to.x - from.x) * share, from.y + (to.y - from.y) * share);
            self.cx.mouse_move(position, none);
            self.settle();
        }
        self.cx.mouse_up(button, to, none);
        self.settle();
    }

    /// Scrolls at a position; positive values move the content down.
    pub fn scroll(&mut self, position: Point, delta: Point) {
        self.cx.scroll(delta, position, true, Modifiers::default());
        self.settle();
    }

    /// Presses keys written like `cmd-shift-p`; several are separated by spaces.
    pub fn press(&mut self, keys: &str) {
        for key in keys.split_whitespace() {
            let Some(stroke) = Keystroke::parse(key) else {
                tracing::warn!(key, "unknown key");
                continue;
            };
            let mut characters = stroke.key.chars();
            let text = match (characters.next(), characters.next()) {
                (Some(character), None) if stroke.modifiers.shift => Some(character.to_uppercase().to_string()),
                (Some(character), None) => Some(character.to_string()),
                _ if stroke.key == "space" => Some(" ".to_owned()),
                _ => None,
            };
            let released = stroke.key.clone();
            self.cx.key_down(&KeyEvent {
                text: text.filter(|_| !stroke.modifiers.command && !stroke.modifiers.control),
                key: stroke.key,
                modifiers: stroke.modifiers,
                repeat: false,
            });
            self.cx.key_up(&released);
            self.settle();
        }
    }

    /// Presses a key and keeps it down until [`release`](Self::release).
    pub fn hold(&mut self, key: &str) {
        self.cx.key_down(&KeyEvent {
            key: key.to_owned(),
            modifiers: Modifiers::default(),
            text: (key == "space").then(|| " ".to_owned()),
            repeat: false,
        });
        self.settle();
    }

    /// Lets go of a key.
    pub fn release(&mut self, key: &str) {
        self.cx.key_up(key);
        self.settle();
    }

    /// Types text into the focused field.
    pub fn type_text(&mut self, text: &str) {
        self.cx.text_input(TextInput::Commit(text.to_owned()));
        self.settle();
    }

    /// The last drawn frame.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Bounds of the element with an accessible name.
    pub fn bounds(&self, label: &str) -> Option<Rect> {
        self.find(label).map(|node| node.bounds)
    }

    /// Renders the application once it has come to rest.
    ///
    /// # Errors
    ///
    /// Returns an error when there is no usable GPU.
    pub fn snapshot(&mut self) -> Result<Snapshot, wui_render::Error> {
        self.settle();
        self.render()
    }

    fn render(&mut self) -> Result<Snapshot, wui_render::Error> {
        let (gpu, renderer) = match &mut self.graphics {
            Some(graphics) => graphics,
            empty => {
                let gpu = Gpu::headless()?;
                let renderer = Renderer::headless(&gpu);
                empty.insert((gpu, renderer))
            }
        };
        renderer.snapshot(gpu, &self.scene)
    }

    /// Renders the application into a PNG file once it has come to rest.
    ///
    /// # Errors
    ///
    /// Returns an error when there is no usable GPU or the file cannot be written.
    pub fn save_snapshot(&mut self, path: &Path) -> Result<(), wui_render::Error> {
        self.settle();
        self.save_frame(path)
    }

    /// Renders the last frame into a PNG file, also in the middle of a movement.
    ///
    /// # Errors
    ///
    /// Returns an error when there is no usable GPU or the file cannot be written.
    pub fn save_frame(&mut self, path: &Path) -> Result<(), wui_render::Error> {
        let snapshot = self.render()?;
        let file = std::fs::File::create(path).map_err(wui_render::Error::File)?;
        snapshot.write_png(std::io::BufWriter::new(file))
    }
}
