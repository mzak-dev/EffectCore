mod export;
mod files;
mod flipbook;
mod graph;
mod inspector;
mod sidebar;
mod timeline;
mod transport;

use std::cell::OnceCell;
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use effectcore_core::{NodeId, NodeKind, Param, PlanError, Preset, PresetGroup, Project, Value};
use effectcore_protocol::{EngineState, FrameHeader, MAX_HEIGHT, MAX_WIDTH, Problem, USUAL_MEMORY_LIMIT};
use wui::scene::{ImageData, ImageDraw, PhysicalSize, Primitive};
use wui::{
    App, ClickEvent, Context, CursorStyle, Div, DragEvent, Entity, InteractiveElement as _, IntoElement, KeyEvent,
    LayoutStyled as _, Overlay, ParentElement as _, Placement, PlatformRequest, Rect, Render, Role, ScrollEvent,
    Styled as _, Task, WeakEntity, canvas, div, splitter, text,
};

use self::export::ExportView;
use self::files::{Next, Watch};
use self::graph::GraphView;
use self::timeline::{TimelineView, Track};
use crate::bench::Bench;
use crate::details::{self, decimal};
use crate::history::History;
use crate::preferences::Preferences;
use crate::supervisor::{Engine, EngineDetails, EngineEvent, EngineOptions, EngineStatus, StartError};
use crate::theme::{self, Icons, Lines};

const STATUS_BAR: f32 = 28.0;
/// Least height of the picture and of the timeline.
const LEAST_PANE: f32 = 120.0;
const LEAST_GRAPH: f32 = 80.0;

const RADIANS_PER_PIXEL: f32 = 0.008;
const ZOOM_PER_PIXEL: f32 = 0.0015;
const LOWEST_PITCH: f32 = -0.15;
const HIGHEST_PITCH: f32 = 1.5;
const NEAREST: f32 = 2.2;
const FARTHEST: f32 = 18.0;

/// Time over which frames are counted.
const SECOND: Duration = Duration::from_secs(1);

/// Changes that belong together when they are taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Value(Track),
    Key,
    Node(NodeId),
    Length,
}

/// How the editor starts.
#[derive(Debug)]
pub struct EditorOptions {
    /// How to start the engine.
    pub engine: EngineOptions,
    /// Whether the effect plays at once.
    pub plays: bool,
    /// Whether to show buttons that make the engine misbehave.
    pub shows_debug_buttons: bool,
    /// The effect to start with.
    pub preset: Preset,
    /// A project to open in its place.
    pub file: Option<PathBuf>,
    /// Where choices are kept from one start to the next.
    pub preferences: Option<PathBuf>,
    /// Measurements to make instead of waiting for a user.
    pub bench: Option<Bench>,
}

/// The whole window: the picture of the engine, sliders and the state of the engine.
#[derive(Debug)]
pub struct Editor {
    engine: Engine,
    state: EngineState,
    project: Project,
    /// The project as it is in the file, or as it was at first.
    saved: Project,
    path: Option<PathBuf>,
    /// Looks after the file of the project, which other programs may change.
    watch: Watch,
    /// What waits for an answer about changes that are not saved.
    question: Option<Next>,
    /// A short message, and what hides it.
    notice: Option<(String, Task)>,
    /// The preset the project comes from.
    preset: Option<Preset>,
    /// The part of the list of presets that is unfolded.
    open_group: Option<PresetGroup>,
    selected: Option<NodeId>,
    /// Why the current graph gives no effect; the engine keeps the last one that did.
    plan_error: Option<PlanError>,
    status: EngineStatus,
    image: Option<Arc<ImageData>>,
    header: FrameHeader,
    is_frame_new: bool,
    /// When the frames of the last second arrived.
    arrivals: VecDeque<Instant>,
    /// Shows that the picture stands still, a second after the last frame.
    rest: Option<Task>,
    details: EngineDetails,
    shows_details: bool,
    /// Moves the times in the popover on.
    tick: Option<Task>,
    icons: Icons,
    lines: Lines,
    history: History<Project, Step>,
    timeline: TimelineView,
    timeline_height: f32,
    graph: GraphView,
    graph_height: f32,
    export: ExportView,
    shows_debug_buttons: bool,
    bench: Option<Bench>,
    preferences: Option<PathBuf>,
}

impl Editor {
    /// Starts the engine and shows the editor in the window.
    ///
    /// # Errors
    ///
    /// Returns an error when the engine cannot be watched. An engine that does not start only shows a message.
    pub fn open(options: EditorOptions, cx: &mut App) -> Result<Entity<Self>, StartError> {
        cx.set_background(theme::CANVAS);
        cx.set_global(theme::menu_style());
        // The engine can fail to start, but an entity cannot, so the engine comes first and gets to know it later.
        let editor = Rc::new(OnceCell::<WeakEntity<Self>>::new());
        let target = Rc::clone(&editor);
        let news = cx.channel(move |event, cx| {
            if let Some(editor) = target.get() {
                editor.update(cx, |this, cx| this.on_engine_event(event, cx));
            }
        });
        // The size is a guess until the window is laid out for the first time.
        let mut state = EngineState::new(960, 540);
        state.set_playing(options.plays);
        if let Some(kept) = options.preferences.as_deref().and_then(Preferences::read) {
            state.memory_limit = kept.memory_limit;
        }
        let project = Project::from(options.preset);
        let plan = project.plan();
        let program = options.engine.program.clone();
        let engine = Engine::start(options.engine, state, plan.as_ref().ok(), move |event| news.send(event))?;
        if options.bench.is_some() {
            let target = Rc::clone(&editor);
            let wakes = cx.channel(move |sent: Instant, cx| {
                if let Some(editor) = target.get() {
                    editor.update(cx, |this, _| {
                        if let Some(bench) = &mut this.bench {
                            bench.record_wake(sent.elapsed());
                        }
                    });
                }
            });
            Bench::start_wakes(move |sent| wakes.send(sent))?;
        }
        let entity = cx.new_entity(|_| Self {
            engine,
            state,
            selected: project.graph.first(NodeKind::Emitter).map(|node| node.id),
            saved: project.clone(),
            project,
            path: None,
            watch: Watch::default(),
            question: None,
            notice: None,
            preset: Some(options.preset),
            open_group: Some(options.preset.group()),
            plan_error: plan.err(),
            status: EngineStatus::Starting,
            image: None,
            header: FrameHeader::default(),
            is_frame_new: false,
            arrivals: VecDeque::new(),
            rest: None,
            details: EngineDetails::default(),
            shows_details: false,
            tick: None,
            icons: Icons::new(),
            lines: Lines::default(),
            history: History::new(),
            timeline: TimelineView::default(),
            timeline_height: 200.0,
            graph: GraphView::default(),
            graph_height: 230.0,
            export: ExportView::new(program),
            shows_debug_buttons: options.shows_debug_buttons,
            bench: options.bench,
            preferences: options.preferences,
        });
        let is_first = editor.set(entity.downgrade()).is_ok();
        debug_assert!(is_first, "the editor is opened once");
        cx.set_root(entity.clone());
        entity.update(cx, |this, cx| {
            if let Some(file) = options.file {
                Self::open_file(file, cx);
            }
            this.watch_file(cx);
        });
        let target = entity.downgrade();
        cx.on_global_action(App::CLOSE_WINDOW, move |cx| {
            target.update(cx, |this, cx| this.leave(Next::Close, cx));
        });
        Ok(entity)
    }

    /// How the engine is doing.
    pub fn status(&self) -> &EngineStatus {
        &self.status
    }

    /// The effect.
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Size and timings of the last frame.
    pub fn header(&self) -> &FrameHeader {
        &self.header
    }

    /// What the engine was asked to show.
    pub fn state(&self) -> &EngineState {
        &self.state
    }

    /// What is known about the engine.
    pub fn details(&self) -> &EngineDetails {
        &self.details
    }

    /// The engine, for tests that make it misbehave.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    fn on_engine_event(&mut self, event: EngineEvent, cx: &mut Context<'_, Self>) {
        match event {
            EngineEvent::Status(status) => {
                if let Some(bench) = &mut self.bench {
                    bench.record_status(&status);
                }
                self.status = status;
            }
            EngineEvent::Details(details) => {
                self.details = details;
                if !self.shows_details {
                    return;
                }
            }
            EngineEvent::Frame { image, header, latency } => {
                if let Some(bench) = &mut self.bench {
                    bench.record_engine_frame(&header, latency);
                }
                self.image = Some(image);
                let last = self.last_frame();
                // A picture from before a jump to the start can still come, so only the way to the end counts.
                let has_ended = header.frame >= last && self.header.frame < last;
                self.header = header;
                if has_ended && self.state.is_playing() && !self.project.timeline.loops {
                    self.scrub(last, cx);
                }
                self.is_frame_new = true;
                self.arrivals.push_back(Instant::now());
                self.rest = Some(cx.after(SECOND + Duration::from_millis(50), |_, cx| cx.notify()));
            }
        }
        cx.notify();
    }

    fn show_details(&mut self, shows_details: bool, cx: &mut Context<'_, Self>) {
        self.shows_details = shows_details;
        self.tick = None;
        if shows_details {
            self.tick = Some(cx.after(SECOND, |this, cx| this.show_details(true, cx)));
        }
        cx.notify();
    }

    /// Tells the engine that the effect has changed.
    fn update_plan(&mut self, cx: &mut Context<'_, Self>) {
        match self.project.plan() {
            Ok(plan) => {
                self.engine.play(plan);
                self.plan_error = None;
            }
            Err(error) => self.plan_error = Some(error),
        }
        cx.notify();
    }

    /// Changes the effect in a way that can be taken back.
    fn edit(&mut self, step: Option<Step>, change: impl FnOnce(&mut Project), cx: &mut Context<'_, Self>) {
        let before = self.project.clone();
        change(&mut self.project);
        if before != self.project {
            self.history.record(before, step);
            self.update_plan(cx);
        }
    }

    fn edit_value(
        &mut self,
        step: Option<Step>,
        (node, param): Track,
        change: impl FnOnce(&mut Value),
        cx: &mut Context<'_, Self>,
    ) {
        self.edit(
            step,
            |project| {
                let value = project.graph.node_mut(node).and_then(|node| node.value_mut(param));
                if let Some(value) = value {
                    change(value);
                }
            },
            cx,
        );
    }

    fn undo(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(project) = self.history.undo(&self.project) {
            self.project = project;
            self.update_plan(cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(project) = self.history.redo(&self.project) {
            self.project = project;
            self.update_plan(cx);
        }
    }

    /// Changes a parameter at the frame that is shown.
    fn set(&mut self, node: NodeId, param: Param, value: f32, cx: &mut Context<'_, Self>) {
        let frame = self.frame();
        let track = (node, param);
        self.edit_value(Some(Step::Value(track)), track, |place| place.set_at(frame, value), cx);
    }

    fn change(&mut self, change: impl FnOnce(&mut EngineState), cx: &mut Context<'_, Self>) {
        change(&mut self.state);
        self.engine.show(self.state);
        cx.notify();
    }

    /// Writes the choices down for the next start.
    fn keep_preferences(&self, cx: &mut Context<'_, Self>) {
        let Some(path) = self.preferences.clone() else { return };
        let preferences = Preferences {
            memory_limit: self.state.memory_limit,
        };
        cx.spawn(
            move || preferences.write(&path),
            |_, written, _| {
                if let Err(error) = written {
                    tracing::warn!(%error, "the choices are not kept");
                }
            },
        )
        .detach();
    }

    /// Asks for frames as large as the viewport.
    fn fit(&mut self, bounds: Rect, cx: &Context<'_, Self>) {
        let PhysicalSize { width, height } = PhysicalSize::from_logical(bounds.size(), cx.scale());
        let (width, height) = limit_size(width, height);
        if (width, height) != (self.state.width, self.state.height) {
            (self.state.width, self.state.height) = (width, height);
            self.engine.show(self.state);
        }
    }

    fn orbit(&mut self, event: &DragEvent, cx: &mut Context<'_, Self>) {
        let delta = event.delta;
        if delta.x != 0.0 || delta.y != 0.0 {
            self.change(
                |state| {
                    let camera = &mut state.camera;
                    camera.yaw = (camera.yaw - delta.x * RADIANS_PER_PIXEL).rem_euclid(TAU);
                    camera.pitch = (camera.pitch + delta.y * RADIANS_PER_PIXEL).clamp(LOWEST_PITCH, HIGHEST_PITCH);
                },
                cx,
            );
        }
    }

    fn zoom(&mut self, event: &ScrollEvent, cx: &mut Context<'_, Self>) {
        let factor = (-event.delta.y * ZOOM_PER_PIXEL).exp();
        self.change(
            |state| state.camera.distance = (state.camera.distance * factor).clamp(NEAREST, FARTHEST),
            cx,
        );
    }

    /// Goes on with the measurements, which keep the window drawing all the time.
    fn run_bench(&mut self, cx: &mut Context<'_, Self>) {
        let Some(bench) = &mut self.bench else { return };
        let step = bench.on_draw();
        self.state.set_playing(step.turns_camera);
        if step.turns_camera {
            self.state.camera.yaw = (self.state.camera.yaw + 0.02).rem_euclid(TAU);
            self.engine.show(self.state);
        }
        if let Some(command) = step.misbehavior {
            self.engine.misbehave(command);
        }
        if step.restarts {
            self.engine.restart();
        }
        if step.is_over {
            cx.quit();
        }
        cx.notify();
    }

    fn title_bar(&self, cx: &Context<'_, Self>) -> Div {
        let (size_icon, size_label) = if cx.is_window_maximized() {
            (&self.icons.restore, "Przywróć okno")
        } else {
            (&self.icons.maximize, "Maksymalizuj okno")
        };
        div()
            .moves_window()
            .flex()
            .items_center()
            .no_shrink()
            .h(theme::TITLE_BAR)
            .pl(16.0)
            .border_b(1.0)
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap(4.0)
                    .min_w(0.0)
                    .child(div().weight(600).child(text("EffectCore")))
                    .child(
                        div()
                            .mx(8.0)
                            .truncate()
                            .text_color(theme::MUTED)
                            .child(text(self.name() + if self.is_changed() { " •" } else { "" })),
                    )
                    .child(
                        theme::icon_button("open", "Otwórz projekt", self.icons.open.as_ref())
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.leave(Next::Open, cx))),
                    )
                    .child(
                        theme::icon_button("save", "Zapisz projekt", self.icons.save.as_ref())
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.save(false, None, cx))),
                    ),
            )
            .child(self.mode_switch(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .justify_end()
                    .gap(4.0)
                    .px(12.0)
                    .child(
                        theme::icon_button("undo", "Cofnij", self.icons.undo.as_ref())
                            .disabled(!self.history.can_undo())
                            .disabled_style(|style| style.opacity(0.35))
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.undo(cx))),
                    )
                    .child(
                        theme::icon_button("redo", "Ponów", self.icons.redo.as_ref())
                            .disabled(!self.history.can_redo())
                            .disabled_style(|style| style.opacity(0.35))
                            .on_click(cx.listener(|this, _: &ClickEvent, cx| this.redo(cx))),
                    ),
            )
            .child(
                theme::window_button("window-minimize", "Minimalizuj okno", self.icons.minimize.as_ref())
                    .on_click(|_, cx| cx.request(PlatformRequest::Minimize)),
            )
            .child(
                theme::window_button("window-size", size_label, size_icon.as_ref())
                    .on_click(|_, cx| cx.request(PlatformRequest::ToggleMaximize)),
            )
            .child(
                theme::window_button("window-close", "Zamknij okno", self.icons.close.as_ref())
                    .hover(|style| style.bg(theme::BAD).text_color(theme::CANVAS))
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.leave(Next::Close, cx))),
            )
    }

    fn viewport(&self, cx: &Context<'_, Self>) -> Div {
        let editor = cx.weak();
        let image = self.image.clone();
        let picture = canvas(move |bounds, cx| {
            editor.update(cx, |editor, cx| editor.fit(bounds, cx));
            if let Some(image) = image {
                cx.scene().push(Primitive::Image(ImageDraw {
                    image,
                    // While the window changes its size, the last frame is stretched for a moment.
                    rect: bounds,
                    radius: 0.0,
                    opacity: 1.0,
                }));
            }
        });
        div()
            .id("viewport")
            .flex_1()
            .min_h(0.0)
            .w_full()
            .overflow_hidden()
            .bg(theme::CANVAS)
            .cursor(CursorStyle::Grab)
            .on_drag(cx.listener(|this, event: &DragEvent, cx| this.orbit(event, cx)))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, cx| this.zoom(event, cx)))
            .child(picture)
            .children(self.message(cx))
            .children(self.warning())
            .children(self.notice())
    }

    /// Heights of the graph and of the timeline that fit into the window.
    fn pane_heights(&self, cx: &App) -> (f32, f32) {
        let room = cx.window_size().height - theme::TITLE_BAR - STATUS_BAR - LEAST_PANE;
        let timeline = self.timeline_height.min(room - LEAST_GRAPH).max(LEAST_PANE);
        (self.graph_height.min(room - timeline).max(0.0), timeline)
    }

    /// The bar on top of the graph or the timeline.
    fn pane_splitter(is_graph: bool, cx: &Context<'_, Self>) -> Div {
        let resize = cx.listener(move |this, event: &DragEvent, cx| {
            let (graph, timeline) = this.pane_heights(cx);
            let moved = event.delta.y;
            if is_graph {
                this.graph_height = (graph - moved).max(LEAST_GRAPH);
            } else {
                // What the timeline gets, the graph loses.
                let moved = moved.max(LEAST_GRAPH - graph).min(timeline - LEAST_PANE);
                (this.graph_height, this.timeline_height) = (graph + moved, timeline - moved);
            }
            cx.notify();
        });
        let (id, label) = if is_graph {
            ("split-graph", "Wysokość grafu")
        } else {
            ("split-timeline", "Wysokość osi czasu")
        };
        splitter(id, label, false, resize).no_shrink().h(5.0).mb(-5.0)
    }

    /// A short message about something that has just happened.
    fn notice(&self) -> Option<Div> {
        let (notice, _) = self.notice.as_ref()?;
        Some(
            div()
                .id("notice")
                .role(Role::Status, notice.clone())
                .absolute()
                .right(12.0)
                .top(12.0)
                .max_w(420.0)
                .px(12.0)
                .py(8.0)
                .rounded(8.0)
                .border(1.0)
                .border_color(theme::BORDER_STRONG)
                .bg(theme::RAISED)
                .wrap_text()
                .child(text(notice.clone())),
        )
    }

    /// Keys that no focused element has used. A focused button keeps the space bar for itself.
    fn on_key(&mut self, event: &KeyEvent, cx: &mut Context<'_, Self>) {
        let modifiers = event.modifiers;
        if modifiers.command && !modifiers.alt {
            match (event.key.as_str(), modifiers.shift) {
                ("s", asks) => self.save(asks, None, cx),
                ("o", false) => self.leave(Next::Open, cx),
                ("z", false) => self.undo(cx),
                ("z", true) | ("y", false) => self.redo(cx),
                _ => {}
            }
            return;
        }
        if !modifiers.is_empty() {
            return;
        }
        match event.key.as_str() {
            "space" if !event.repeat && cx.focused().is_none() => self.toggle_playing(cx),
            "left" => self.step(false, cx),
            "right" => self.step(true, cx),
            "home" => self.scrub(0, cx),
            "end" => self.scrub(self.last_frame(), cx),
            "delete" | "backspace" => self.delete(cx),
            _ => {}
        }
    }

    /// What is wrong with the effect, although the engine works.
    fn warning(&self) -> Option<Div> {
        let label = match (self.plan_error, self.header.problem()) {
            (Some(PlanError::NoRender), _) => "Brakuje elementu Render. Widać ostatni działający efekt.",
            (Some(PlanError::NoSimulation), _) => {
                "Render nie jest połączony z symulacją. Widać ostatni działający efekt."
            }
            (Some(PlanError::TooManyEmitters), _) => "Za dużo emiterów. Widać ostatni działający efekt.",
            (Some(PlanError::TooManyForces), _) => "Za dużo sił. Widać ostatni działający efekt.",
            (Some(_), _) => "Efekt jest niepełny. Widać ostatni działający efekt.",
            (None, Some(Problem::SmallerGrid)) => "Za mało pamięci karty na tę siatkę. Silnik użył mniejszej.",
            (None, Some(_)) => "Silnik nie może odczytać tego efektu.",
            (None, None) => return None,
        };
        Some(
            div()
                .absolute()
                .left(12.0)
                .top(12.0)
                .max_w(420.0)
                .px(12.0)
                .py(8.0)
                .rounded(8.0)
                .border(1.0)
                .border_color(theme::BUSY)
                .bg(theme::RAISED)
                .wrap_text()
                .child(text(label)),
        )
    }

    /// What lies over the picture while the engine does not work.
    fn message(&self, cx: &Context<'_, Self>) -> Option<Div> {
        let (title, details) = match &self.status {
            EngineStatus::Running { .. } => return None,
            EngineStatus::Starting => {
                // After a restart the old picture stays until there is a new one.
                let label = div().text_color(theme::MUTED).child(text("Uruchamianie silnika…"));
                return self.image.is_none().then(|| centered(label));
            }
            EngineStatus::Unresponsive => (
                "Silnik nie odpowiada",
                "Edytor działa dalej. Kamera i ustawienia zostaną zachowane.".to_owned(),
            ),
            EngineStatus::Stopped => (
                "Silnik nie odpowiada",
                "Proces silnika się zakończył. Kamera i ustawienia zostaną zachowane.".to_owned(),
            ),
            EngineStatus::Failed(error) => ("Nie udało się uruchomić silnika", error.to_string()),
        };
        let restart = theme::primary_button("restart", "Uruchom silnik ponownie").on_click(cx.listener(
            |this, _: &ClickEvent, _| {
                this.engine.restart();
            },
        ));
        let card = div()
            .flex_col()
            .items_center()
            .gap(12.0)
            .p(20.0)
            .max_w(380.0)
            .rounded(10.0)
            .border(1.0)
            .border_color(theme::BORDER_STRONG)
            .bg(theme::RAISED)
            .child(div().text_size(15.0).weight(600).child(text(title)))
            .child(
                div()
                    .text_color(theme::MUTED)
                    .text_center()
                    .wrap_text()
                    .child(text(details)),
            )
            .child(restart);
        Some(centered(card))
    }

    /// How many frames came in the last second. The engine draws only when something changes.
    fn rate(&self) -> String {
        match self.arrivals.len() {
            0 => "obraz bez zmian".to_owned(),
            frames => format!("{frames} kl./s"),
        }
    }

    fn details_popover(&self, cx: &Context<'_, Self>) -> Overlay {
        let restart = theme::secondary_button("details-restart", "Uruchom silnik ponownie").on_click(cx.listener(
            |this, _: &ClickEvent, _| {
                this.engine.restart();
            },
        ));
        let mut memory = theme::segments();
        for (label, megabytes) in [
            ("1 GB", 1024),
            ("2 GB", USUAL_MEMORY_LIMIT),
            ("4 GB", 4096),
            ("8 GB", 8192),
        ] {
            let choice = theme::segment(
                ("memory-limit", megabytes as usize),
                label,
                self.state.memory_limit == megabytes,
            );
            memory = memory.child(choice.on_click(cx.listener(move |this, _: &ClickEvent, cx| {
                this.change(|state| state.memory_limit = megabytes, cx);
                this.keep_preferences(cx);
            })));
        }
        let content = details::popover(&self.status, &self.details, &self.header, self.rate(), memory, restart);
        Overlay::new(content)
            .placement(Placement::AboveStart)
            .gap(8.0)
            .on_dismiss(cx.callback(|this, cx| this.show_details(false, cx)))
    }

    fn status_bar(&self, cx: &Context<'_, Self>) -> Div {
        let bar = div()
            .flex()
            .items_center()
            .no_shrink()
            .gap(18.0)
            .h(STATUS_BAR)
            .px(16.0)
            .border_t(1.0)
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .text_size(theme::SMALL)
            .text_color(theme::MUTED)
            .child(
                details::status_button(&self.status)
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.show_details(true, cx)))
                    .maybe_overlay(self.shows_details.then(|| self.details_popover(cx))),
            )
            .child(div().flex_1());
        if self.image.is_none() {
            return bar;
        }
        let FrameHeader {
            width,
            height,
            grid_size: [across, height_in_cells, deep],
            total_ms,
            simulation_ms,
            ..
        } = self.header;
        bar.child(text(self.rate()))
            .child(text(format!("symulacja {} ms", decimal(simulation_ms))))
            .child(text(format!("obraz {} ms", decimal(total_ms))))
            .child(text(format!("{width} × {height}")))
            .child(text(format!("siatka {across} × {height_in_cells} × {deep}")))
    }
}

impl Render for Editor {
    fn render(&mut self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if std::mem::take(&mut self.is_frame_new) {
            self.engine.frame_shown();
        }
        while self.arrivals.pop_front_if(|time| time.elapsed() > SECOND).is_some() {}
        self.run_bench(cx);
        let (graph_height, timeline_height) = self.pane_heights(cx);
        let is_export = self.export.is_open;
        let graph = (!is_export).then(|| [Self::pane_splitter(true, cx), self.graph(graph_height, cx)]);
        let panel = if is_export {
            self.export_panel(cx)
        } else {
            self.inspector(cx)
        };
        div()
            .size_full()
            .flex_col()
            .text_size(theme::TEXT_SIZE)
            .text_color(theme::TEXT)
            .bg(theme::SURFACE)
            .on_key_down(cx.listener(|this, event: &KeyEvent, cx| this.on_key(event, cx)))
            .child(self.title_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(0.0)
                    .child(self.sidebar(cx))
                    .child(
                        div()
                            .flex_col()
                            .flex_1()
                            .min_w(0.0)
                            .h_full()
                            .child(if is_export && self.export.is_flipbook {
                                self.sheet_pane(cx)
                            } else {
                                self.viewport(cx)
                            })
                            .children(graph.into_iter().flatten())
                            .child(Self::pane_splitter(false, cx))
                            .child(self.timeline(timeline_height, cx)),
                    )
                    .child(panel),
            )
            .child(self.status_bar(cx))
            .maybe_overlay(self.question(cx).or_else(|| self.export_question(cx)))
    }
}

fn centered(content: Div) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(content)
}

/// The largest size with the same proportions that fits into the shared memory.
fn limit_size(width: u32, height: u32) -> (u32, u32) {
    let (width, height) = (width.max(1), height.max(1));
    if width <= MAX_WIDTH && height <= MAX_HEIGHT {
        return (width, height);
    }
    let factor = (f64::from(MAX_WIDTH) / f64::from(width)).min(f64::from(MAX_HEIGHT) / f64::from(height));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "smaller than the positive number it comes from"
    )]
    let scaled = |value: u32| (f64::from(value) * factor).floor().max(1.0) as u32;
    (scaled(width), scaled(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_their_proportions_when_the_window_is_huge() {
        assert_eq!(limit_size(1280, 720), (1280, 720));
        assert_eq!(limit_size(7680, 2160), (3840, 1080));
        assert_eq!(limit_size(0, 5), (1, 5));
    }
}
