use std::any::{Any, TypeId};
use std::collections::{HashMap, VecDeque};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use taffy::{AvailableSpace, NodeId};
use web_time::{Duration, Instant};
use wui_text::TextSystem;

use crate::element::{AnyElement, IntoElement, Render};
use crate::entity::{Entity, EntityId, EntityMap, WeakEntity};
use crate::event::CursorStyle;
use crate::executor::{Executor, Sender, Task};
use crate::frame::ActionListener;
use crate::keymap::{Action, KeyBinding, Keymap, Keystroke};
use crate::platform::SystemClipboard;
use crate::window::Window;

type Callback = Box<dyn FnOnce(&mut App)>;
type Observer = Rc<dyn Fn(&mut App) -> bool>;
type Subscriber = Rc<dyn Fn(&dyn Any, &mut App) -> bool>;
type PathCallback = Box<dyn FnOnce(Option<PathBuf>, &mut App)>;

/// Dialog for choosing a file or folder.
pub struct PathPrompt {
    /// Whether to choose a folder instead of a file.
    pub folder: bool,
    /// Name to suggest when the chosen file will be written; `None` for opening.
    pub save_as: Option<String>,
    /// Folder shown first.
    pub directory: Option<PathBuf>,
    /// Receives the choice, or `None` when cancelled.
    pub callback: PathCallback,
}

impl std::fmt::Debug for PathPrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PathPrompt")
            .field("folder", &self.folder)
            .field("save_as", &self.save_as)
            .finish_non_exhaustive()
    }
}

/// Something only the window system can do.
#[derive(Debug)]
#[non_exhaustive]
pub enum PlatformRequest {
    /// Let the user move the window with the mouse.
    MoveWindow,
    /// Zoom or restore the window.
    ToggleMaximize,
    /// Fill the whole screen, or stop doing so.
    SetFullScreen(bool),
    /// Put the window into the Dock or task bar.
    Minimize,
    /// Tell the user that something happened while the application was in the background.
    Attention,
    /// Hide the whole application, where the system can do that.
    Hide,
    /// Change the window title.
    SetTitle(String),
    /// Ask for a file or folder.
    Prompt(PathPrompt),
    /// Close the app.
    Quit,
}

struct Timer {
    due: Instant,
    active: Rc<std::cell::Cell<bool>>,
    callback: Callback,
}

/// The whole application: entities, input, text and the window.
pub struct App {
    pub(crate) entities: EntityMap,
    globals: HashMap<TypeId, Box<dyn Any>>,
    observers: HashMap<EntityId, Vec<Observer>>,
    subscribers: HashMap<EntityId, Vec<Subscriber>>,
    notified: VecDeque<EntityId>,
    deferred: VecDeque<Callback>,
    executor: Executor,
    timers: Vec<Timer>,
    pub(crate) text: TextSystem,
    pub(crate) window: Window,
    pub(crate) keymap: Keymap,
    pub(crate) global_actions: HashMap<Action, ActionListener>,
    pub(crate) root: Option<Rc<dyn Fn(&mut App) -> AnyElement>>,
    requests: Vec<PlatformRequest>,
    quit_listeners: Vec<ActionListener>,
    drop_listener: Option<Rc<dyn Fn(&Path, &mut App)>>,
    clipboard: Clipboard,
    /// Set in tests, where time only moves when told to.
    clock: Option<Instant>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App").finish_non_exhaustive()
    }
}

/// The system clipboard, or a private one for tests.
enum Clipboard {
    System(SystemClipboard),
    Private(String),
}

impl App {
    /// Dispatched when the user closes the window. Without a handler the application quits.
    pub const CLOSE_WINDOW: Action = Action("window::Close");

    /// Creates an application using the system clipboard and clock.
    pub fn new() -> Self {
        Self::with(Clipboard::System(SystemClipboard::default()), None)
    }

    /// Creates an application isolated from the system, for tests and snapshots.
    pub fn isolated() -> Self {
        Self::with(Clipboard::Private(String::new()), Some(Instant::now()))
    }

    fn with(clipboard: Clipboard, clock: Option<Instant>) -> Self {
        Self {
            entities: EntityMap::default(),
            globals: HashMap::new(),
            observers: HashMap::new(),
            subscribers: HashMap::new(),
            notified: VecDeque::new(),
            deferred: VecDeque::new(),
            executor: Executor::new(),
            timers: Vec::new(),
            text: TextSystem::new(),
            window: Window::new(),
            keymap: Keymap::default(),
            global_actions: HashMap::new(),
            root: None,
            requests: Vec::new(),
            quit_listeners: Vec::new(),
            drop_listener: None,
            clipboard,
            clock,
        }
    }

    /// Shows a view in the window.
    pub fn set_root<V: Render>(&mut self, view: Entity<V>) {
        self.root = Some(Rc::new(move |_| view.clone().into_element()));
        self.refresh();
    }

    /// Creates an entity.
    pub fn new_entity<T: 'static>(&mut self, build: impl FnOnce(&mut Context<'_, T>) -> T) -> Entity<T> {
        let entity = self.entities.reserve::<T>();
        let value = build(&mut Context::new(self, entity.clone()));
        self.entities.put_back(entity.id(), Box::new(value));
        entity
    }

    /// Draws a new frame soon.
    pub fn refresh(&mut self) {
        self.window.needs_frame = true;
    }

    /// Whether something changed since the last frame.
    pub fn needs_frame(&self) -> bool {
        self.window.needs_frame
    }

    /// The text system, for shaping lines while painting.
    pub fn text_system(&mut self) -> &mut TextSystem {
        &mut self.text
    }

    /// Runs `f` after the current event has been handled.
    pub fn defer(&mut self, f: impl FnOnce(&mut App) + 'static) {
        self.deferred.push_back(Box::new(f));
    }

    /// Stores a value available everywhere, such as the theme.
    pub fn set_global<G: 'static>(&mut self, value: G) {
        self.globals.insert(TypeId::of::<G>(), Box::new(value));
        self.refresh();
    }

    /// A value stored with [`set_global`](Self::set_global).
    pub fn try_global<G: 'static>(&self) -> Option<&G> {
        self.globals.get(&TypeId::of::<G>())?.downcast_ref()
    }

    /// Like [`try_global`](Self::try_global), for values set up when the app starts.
    ///
    /// # Panics
    ///
    /// Panics when the value was never set.
    #[expect(
        clippy::expect_used,
        reason = "documented panic about a mistake in the setup of the app"
    )]
    pub fn global<G: 'static>(&self) -> &G {
        self.try_global().expect("global value is set when the app starts")
    }

    /// Time to use for animations; stands still in tests.
    pub fn now(&self) -> Instant {
        self.clock.unwrap_or_else(Instant::now)
    }

    /// Moves the clock of an [`isolated`](Self::isolated) app and runs the timers that became due.
    pub fn advance_clock(&mut self, duration: Duration) {
        if let Some(clock) = &mut self.clock {
            *clock += duration;
        }
        self.run_timers();
    }

    /// Runs `f` after a delay unless the returned task is dropped.
    pub fn after(&mut self, delay: Duration, f: impl FnOnce(&mut App) + 'static) -> Task {
        let (task, active) = Task::new();
        self.timers.push(Timer {
            due: self.now() + delay,
            active,
            callback: Box::new(f),
        });
        task
    }

    /// When the next timer is due.
    pub fn next_timer(&self) -> Option<Instant> {
        self.timers
            .iter()
            .filter(|timer| timer.active.get())
            .map(|timer| timer.due)
            .min()
    }

    /// Runs timers that are due.
    pub fn run_timers(&mut self) {
        let now = self.now();
        let (due, waiting) = std::mem::take(&mut self.timers)
            .into_iter()
            .partition::<Vec<_>, _>(|timer| timer.due <= now);
        self.timers = waiting;
        for timer in due {
            if timer.active.get() {
                (timer.callback)(self);
            }
        }
        self.flush();
    }

    /// Runs `work` on a worker thread and passes its result to `done` in the UI.
    pub fn spawn<R: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(R, &mut App) + 'static,
    ) -> Task {
        self.executor.spawn(work, done)
    }

    /// Creates a way for other threads to send messages to the UI.
    pub fn channel<M: Send + 'static>(&mut self, handler: impl Fn(M, &mut App) + 'static) -> Sender<M> {
        self.executor.channel(handler)
    }

    pub(crate) fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.executor.set_waker(wake);
    }

    /// Handles everything that arrived from other threads.
    pub fn poll(&mut self) {
        while let Some(call) = self.executor.poll() {
            call(self);
            self.refresh();
        }
        self.flush();
    }

    /// Whether background work is still running.
    pub fn is_busy(&self) -> bool {
        self.executor.is_busy()
    }

    /// Adds key bindings; later ones win.
    pub fn bind_keys(&mut self, bindings: impl IntoIterator<Item = KeyBinding>) {
        self.keymap.add(bindings);
    }

    /// Replaces all key bindings; later ones win.
    pub fn set_key_bindings(&mut self, bindings: impl IntoIterator<Item = KeyBinding>) {
        self.keymap = Keymap::default();
        self.keymap.add(bindings);
    }

    /// The keys that trigger an action, for display.
    pub fn keys_for(&self, action: Action) -> Option<String> {
        let keys = self.keymap.keys_for(action)?;
        Some(keys.iter().map(Keystroke::to_string).collect::<Vec<_>>().join(" "))
    }

    /// Handles an action wherever the focus is, when no element does.
    pub fn on_global_action(&mut self, action: Action, listener: impl Fn(&mut App) + 'static) {
        self.global_actions.insert(action, Rc::new(listener));
    }

    /// Runs `listener` once before the application ends, however that happens.
    pub fn on_quit(&mut self, listener: impl Fn(&mut App) + 'static) {
        self.quit_listeners.push(Rc::new(listener));
    }

    /// Ends the application after the current work, whatever is still open.
    pub fn quit(&mut self) {
        self.request(PlatformRequest::Quit);
    }

    /// Tells the application that it ends.
    pub(crate) fn run_quit_listeners(&mut self) {
        for listener in std::mem::take(&mut self.quit_listeners) {
            listener(self);
        }
    }

    /// Handles files dropped onto the window; the mouse position tells where.
    pub fn on_file_drop(&mut self, listener: impl Fn(&Path, &mut App) + 'static) {
        self.drop_listener = Some(Rc::new(listener));
    }

    /// Handles a file dropped onto the window.
    pub fn drop_file(&mut self, path: &Path) {
        if let Some(listener) = self.drop_listener.clone() {
            listener(path, self);
        }
        self.flush();
    }

    /// Asks the window system for something.
    pub fn request(&mut self, request: PlatformRequest) {
        self.requests.push(request);
    }

    /// Requests made since the last call.
    pub fn take_requests(&mut self) -> Vec<PlatformRequest> {
        std::mem::take(&mut self.requests)
    }

    /// Cursor for the current mouse position.
    pub fn cursor(&self) -> CursorStyle {
        self.window.cursor()
    }

    /// Puts text on the clipboard.
    pub fn write_clipboard(&mut self, text: impl Into<String>) {
        let text = text.into();
        match &mut self.clipboard {
            Clipboard::System(clipboard) => clipboard.write(text),
            Clipboard::Private(content) => *content = text,
        }
    }

    /// Text on the clipboard.
    pub fn read_clipboard(&mut self) -> Option<String> {
        match &mut self.clipboard {
            Clipboard::System(clipboard) => clipboard.read(),
            Clipboard::Private(content) => Some(content.clone()).filter(|text| !text.is_empty()),
        }
    }

    /// Remembers what the browser pasted, which it only tells when the user pastes.
    #[cfg(target_family = "wasm")]
    pub(crate) fn receive_clipboard(&mut self, text: String) {
        if let Clipboard::System(clipboard) = &mut self.clipboard {
            clipboard.receive(text);
        }
    }

    pub(crate) fn compute_layout(&mut self, node: NodeId, width: AvailableSpace, height: AvailableSpace) {
        self.window.layout.compute(node, width, height, &mut self.text);
    }

    /// Delivers notifications and events until nothing is left to do.
    pub fn flush(&mut self) {
        loop {
            if let Some(callback) = self.deferred.pop_front() {
                callback(self);
            } else if let Some(entity) = self.notified.pop_front() {
                self.window.needs_frame = true;
                // Observers that return false have lost their target and are removed.
                let observers = self.observers.remove(&entity).unwrap_or_default();
                let mut kept: Vec<Observer> = Vec::with_capacity(observers.len());
                for observer in observers {
                    if observer(self) {
                        kept.push(observer);
                    }
                }
                if !kept.is_empty() {
                    let added = self.observers.remove(&entity).unwrap_or_default();
                    kept.extend(added);
                    self.observers.insert(entity, kept);
                }
            } else {
                let freed = self.entities.collect();
                if freed.is_empty() {
                    return;
                }
                for id in freed {
                    self.observers.remove(&id);
                    self.subscribers.remove(&id);
                }
            }
        }
    }

    fn emit(&mut self, entity: EntityId, event: Rc<dyn Any>) {
        let subscribers = self.subscribers.get(&entity).cloned().unwrap_or_default();
        self.defer(move |cx| {
            for subscriber in subscribers {
                subscriber(&*event, cx);
            }
        });
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// Access to the [`App`] together with the entity being updated.
pub struct Context<'app, T> {
    app: &'app mut App,
    entity: Entity<T>,
}

impl<T> std::fmt::Debug for Context<'_, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("entity", &self.entity)
            .finish_non_exhaustive()
    }
}

impl<T> Deref for Context<'_, T> {
    type Target = App;

    fn deref(&self) -> &App {
        self.app
    }
}

impl<T> DerefMut for Context<'_, T> {
    fn deref_mut(&mut self) -> &mut App {
        self.app
    }
}

impl<'app, T: 'static> Context<'app, T> {
    pub(crate) fn new(app: &'app mut App, entity: Entity<T>) -> Self {
        Self { app, entity }
    }

    /// Handle to the entity being updated.
    pub fn entity(&self) -> Entity<T> {
        self.entity.clone()
    }

    /// Handle to the entity being updated that does not keep it alive.
    pub fn weak(&self) -> WeakEntity<T> {
        self.entity.downgrade()
    }

    /// Reports a change: redraws and informs observers.
    pub fn notify(&mut self) {
        let id = self.entity.id();
        if !self.app.notified.contains(&id) {
            self.app.notified.push_back(id);
        }
        self.app.refresh();
    }

    /// Sends an event to subscribers.
    pub fn emit<E: 'static>(&mut self, event: E) {
        self.app.emit(self.entity.id(), Rc::new(event));
    }

    /// Turns a method into an event listener.
    pub fn listener<E: ?Sized + 'static>(
        &self,
        listener: impl Fn(&mut T, &E, &mut Context<'_, T>) + 'static,
    ) -> impl Fn(&E, &mut App) + 'static {
        let entity = self.weak();
        move |event, cx| {
            entity.update(cx, |this, cx| listener(this, event, cx));
        }
    }

    /// Turns a method into a callback without an event.
    pub fn callback(&self, callback: impl Fn(&mut T, &mut Context<'_, T>) + 'static) -> impl Fn(&mut App) + 'static {
        let entity = self.weak();
        move |cx| {
            entity.update(cx, |this, cx| callback(this, cx));
        }
    }

    /// Calls `callback` whenever `other` reports a change, as long as both exist.
    pub fn observe<O: 'static>(
        &mut self,
        other: &Entity<O>,
        callback: impl Fn(&mut T, &Entity<O>, &mut Context<'_, T>) + 'static,
    ) {
        let this = self.weak();
        let observed = other.downgrade();
        let observer: Observer = Rc::new(move |cx| {
            let Some(observed) = observed.upgrade() else {
                return false;
            };
            this.update(cx, |this, cx| callback(this, &observed, cx)).is_some()
        });
        self.app.observers.entry(other.id()).or_default().push(observer);
    }

    /// Calls `callback` for every event of type `E` that `other` emits, as long as both exist.
    pub fn subscribe<O: 'static, E: 'static>(
        &mut self,
        other: &Entity<O>,
        callback: impl Fn(&mut T, &Entity<O>, &E, &mut Context<'_, T>) + 'static,
    ) {
        let this = self.weak();
        let emitter = other.downgrade();
        let subscriber: Subscriber = Rc::new(move |event, cx| {
            let (Some(event), Some(emitter)) = (event.downcast_ref::<E>(), emitter.upgrade()) else {
                return true;
            };
            this.update(cx, |this, cx| callback(this, &emitter, event, cx))
                .is_some()
        });
        self.app.subscribers.entry(other.id()).or_default().push(subscriber);
    }

    /// Runs `work` on a worker thread and passes its result to `done`, if the entity still exists then.
    pub fn spawn<R: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(&mut T, R, &mut Context<'_, T>) + 'static,
    ) -> Task {
        let entity = self.weak();
        self.app.spawn(work, move |result, cx| {
            entity.update(cx, |this, cx| done(this, result, cx));
        })
    }

    /// Runs `f` after a delay, if the entity still exists then and the returned task was not dropped.
    pub fn after(&mut self, delay: Duration, f: impl FnOnce(&mut T, &mut Context<'_, T>) + 'static) -> Task {
        let entity = self.weak();
        self.app.after(delay, move |cx| {
            entity.update(cx, f);
        })
    }

    /// Runs `f` after the current event has been handled.
    pub fn defer(&mut self, f: impl FnOnce(&mut T, &mut Context<'_, T>) + 'static) {
        let entity = self.weak();
        self.app.defer(move |cx| {
            entity.update(cx, f);
        });
    }

    /// Creates a way for other threads to send messages to this entity.
    pub fn channel<M: Send + 'static>(
        &mut self,
        handler: impl Fn(&mut T, M, &mut Context<'_, T>) + 'static,
    ) -> Sender<M> {
        let entity = self.weak();
        self.app.channel(move |message, cx| {
            entity.update(cx, |this, cx| handler(this, message, cx));
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    struct Counter(u32);

    #[test]
    fn a_sender_older_than_the_event_loop_wakes_it() {
        let mut cx = App::isolated();
        let sender = cx.channel(|(), _| {});
        let is_awake = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&is_awake);
        cx.set_waker(move || flag.store(true, Ordering::Relaxed));
        sender.send(());
        assert!(is_awake.load(Ordering::Relaxed));
    }

    #[test]
    fn entities_notify_observers_and_are_freed() {
        let mut cx = App::isolated();
        let counter = cx.new_entity(|_| Counter(1));
        let doubled = cx.new_entity(|cx| {
            cx.observe(&counter, |this: &mut Counter, counter, cx| {
                this.0 = counter.read(cx).0 * 2;
            });
            cx.subscribe(&counter, |this: &mut Counter, _, event: &&'static str, _| {
                this.0 += u32::try_from(event.len()).unwrap_or(0);
            });
            Counter(0)
        });
        counter.update(&mut cx, |counter, cx| {
            counter.0 = 4;
            cx.notify();
        });
        cx.flush();
        assert_eq!(doubled.read(&cx).0, 8);
        counter.update(&mut cx, |_, cx| cx.emit("abc"));
        cx.flush();
        assert_eq!(doubled.read(&cx).0, 11);
        let weak = doubled.downgrade();
        drop(doubled);
        cx.flush();
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn background_results_arrive_unless_dropped() {
        let mut cx = App::isolated();
        let counter = cx.new_entity(|_| Counter(0));
        counter.update(&mut cx, |_, cx| {
            cx.spawn(|| 5, |this, result, _| this.0 += result).detach();
            drop(cx.spawn(|| 100, |this, result, _| this.0 += result));
        });
        while cx.is_busy() {
            cx.poll();
            std::thread::yield_now();
        }
        assert_eq!(counter.read(&cx).0, 5);
    }

    #[test]
    fn timers_follow_the_clock() {
        let mut cx = App::isolated();
        let counter = cx.new_entity(|_| Counter(0));
        counter.update(&mut cx, |_, cx| {
            cx.after(Duration::from_millis(100), |this, _| this.0 = 1).detach();
        });
        cx.advance_clock(Duration::from_millis(50));
        assert_eq!(counter.read(&cx).0, 0);
        cx.advance_clock(Duration::from_millis(60));
        assert_eq!(counter.read(&cx).0, 1);
    }
}
