//! The editor with a real engine that hangs, dies or keeps the GPU busy.
//!
//! `cargo test --test watchdog -- --nocapture` prints how long the thread of the window was busy at a time.

#![expect(clippy::print_stdout, reason = "the measured times are for people")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use effectcore_app::bench::Summary;
use effectcore_app::{Editor, EditorOptions, EngineOptions, EngineStatus};
use effectcore_core::{NodeKind, Param, Preset, Project};
use effectcore_protocol::{AppLink, DebugCommand, Signal};
use wui::render::{Gpu, Renderer};
use wui::{Entity, Harness, Modifiers, MouseButton, Point, Rect, Size};

const RESTART: &str = "Uruchom silnik ponownie";
const PATIENCE: Duration = Duration::from_secs(30);

/// Engines that run at the same time would disturb each other's measurements.
fn alone() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Window {
    harness: Harness,
    editor: Entity<Editor>,
}

impl Window {
    fn open(program: PathBuf) -> Self {
        let mut harness = Harness::new(Size::new(1280.0, 800.0), 1.0);
        let options = EditorOptions {
            engine: EngineOptions {
                program,
                ..EngineOptions::beside_app()
            },
            plays: true,
            shows_debug_buttons: false,
            preset: Preset::Smoke,
            file: None,
            preferences: None,
            bench: None,
        };
        let editor = Editor::open(options, &mut harness.cx).expect("the supervisor starts");
        Self { harness, editor }
    }

    /// Opens a window whose engine has drawn a frame in the size of the viewport.
    fn with_engine() -> Self {
        let mut window = Self::open(PathBuf::from(env!("CARGO_BIN_EXE_effectcore-engine")));
        window.wait_for_picture();
        window
    }

    fn wait(&mut self, what: &str, condition: impl Fn(&Editor) -> bool) {
        let editor = self.editor.clone();
        let is_met = self.harness.wait_until(PATIENCE, |cx| condition(editor.read(cx)));
        assert!(is_met, "{what}; the engine is {:?}", self.status());
    }

    fn wait_for_picture(&mut self) {
        self.wait("no picture came", |editor| {
            let (header, state) = (editor.header(), editor.state());
            matches!(editor.status(), EngineStatus::Running { .. })
                && (header.width, header.height) == (state.width, state.height)
        });
    }

    fn status(&self) -> EngineStatus {
        self.editor.read(&self.harness.cx).status().clone()
    }

    fn misbehave(&self, command: DebugCommand) {
        self.editor.read(&self.harness.cx).engine().misbehave(command);
    }

    /// Turns the camera with the mouse, as a user does, and measures every turn of the event loop. Stops early when
    /// `is_over` holds; returns the times and how long everything took.
    fn turn_camera(&mut self, length: Duration, is_over: impl Fn(&EngineStatus) -> bool) -> (Summary, Duration) {
        let cx = &mut self.harness.cx;
        let none = Modifiers::default();
        let mut mouse = Point::new(400.0, 400.0);
        cx.mouse_move(mouse, none);
        cx.mouse_down(MouseButton::Left, mouse, none);
        let mut ticks = Vec::new();
        let started = Instant::now();
        while started.elapsed() < length && !is_over(self.editor.read(cx).status()) {
            let tick = Instant::now();
            mouse.x = if mouse.x > 800.0 { 300.0 } else { mouse.x + 3.0 };
            cx.mouse_move(mouse, none);
            cx.poll();
            if cx.needs_frame() {
                drop(cx.draw());
            }
            ticks.push(tick.elapsed().as_secs_f32() * 1000.0);
            let pause = Duration::from_millis(8);
            std::thread::sleep(pause.saturating_sub(tick.elapsed()));
            cx.advance_clock(pause);
        }
        let took = started.elapsed();
        cx.mouse_up(MouseButton::Left, mouse, none);
        (Summary::new(&ticks), took)
    }
}

/// Far below what a person notices, and far above what the thread needs.
fn assert_quick(what: &str, times: Summary) {
    println!(
        "{what}: {times} ms (median | 99th percentile | maximum) in {} turns",
        times.count
    );
    assert!(times.p99 < 16.0, "the window is slow while {what}: {times}");
    assert!(times.max < 100.0, "the window stood still while {what}: {times}");
}

#[test]
fn a_hung_engine_is_noticed_and_replaced_while_the_window_goes_on() {
    let _alone = alone();
    let mut window = Window::with_engine();
    let (normal, _) = window.turn_camera(Duration::from_secs(3), |_| false);
    assert_quick("the engine works", normal);
    assert!(window.harness.find(RESTART).is_none());

    window.misbehave(DebugCommand::HangCpu);
    let (hung, noticed) = window.turn_camera(Duration::from_secs(5), |status| *status == EngineStatus::Unresponsive);
    assert_quick("the engine hangs", hung);
    println!("the hung engine was noticed after {noticed:?}");
    assert_eq!(window.status(), EngineStatus::Unresponsive);
    assert!((1.9..3.0).contains(&noticed.as_secs_f32()), "noticed after {noticed:?}");

    window.harness.settle();
    let frame = window.editor.read(&window.harness.cx).header().frame;
    assert!(window.harness.click(RESTART), "there is a button to restart");
    let (restarting, _) = window.turn_camera(PATIENCE, |status| matches!(status, EngineStatus::Running { .. }));
    assert_quick("the engine restarts", restarting);
    window.wait_for_picture();
    window.wait("the effect does not go on where it was", |editor| {
        editor.header().frame >= frame
    });
    assert!(window.harness.find(RESTART).is_none());
}

#[test]
fn the_effect_plays_stops_steps_and_starts_again() {
    let _alone = alone();
    let mut window = Window::with_engine();
    window.wait("it does not play", |editor| editor.header().frame > 5);
    window.harness.press("space");
    assert!(!window.editor.read(&window.harness.cx).state().is_playing());
    // A frame may still be on its way.
    window.harness.wait(Duration::from_millis(300));
    std::thread::sleep(Duration::from_millis(300));
    window.harness.settle();
    let frame = window.editor.read(&window.harness.cx).header().frame;
    assert!(window.harness.click("Następna klatka"));
    window.wait("it does not step", |editor| editor.header().frame == frame + 1);
    assert!(window.harness.click("Od początku"));
    window.wait("it does not go back", |editor| editor.header().frame == 0);
    assert!(window.harness.click("Mały wybuch"));
    assert!(window.harness.click("Odtwórz"));
    window.wait("the other effect does not play", |editor| editor.header().frame > 5);
    assert_eq!(window.editor.read(&window.harness.cx).header().problem(), None);
}

#[test]
fn a_crashed_engine_is_noticed_and_replaced() {
    let _alone = alone();
    let mut window = Window::with_engine();
    window.misbehave(DebugCommand::Crash);
    let (crashed, noticed) = window.turn_camera(Duration::from_secs(5), |status| *status == EngineStatus::Stopped);
    assert_quick("the engine crashes", crashed);
    println!("the crash was noticed after {noticed:?}");
    assert_eq!(window.status(), EngineStatus::Stopped);
    let (dead, _) = window.turn_camera(Duration::from_secs(1), |_| false);
    assert_quick("there is no engine", dead);

    window.harness.settle();
    assert!(window.harness.click(RESTART));
    window.wait_for_picture();
}

#[test]
fn a_long_job_for_the_gpu_is_not_mistaken_for_a_hang() {
    let _alone = alone();
    let mut window = Window::with_engine();
    window.misbehave(DebugCommand::LongGpuJob);
    let (busy, _) = window.turn_camera(Duration::from_secs(4), |status| {
        !matches!(status, EngineStatus::Running { .. })
    });
    assert_quick("the GPU is busy", busy);
    assert!(matches!(window.status(), EngineStatus::Running { .. }));
}

const DETAILS: &str = "Szczegóły silnika";

impl Window {
    /// Whether some text in the window contains `part`.
    fn shows(&self, part: &str) -> bool {
        self.harness
            .cx
            .access_nodes()
            .iter()
            .any(|node| node.label.contains(part))
    }
}

#[test]
fn a_click_on_the_state_shows_what_the_engine_tells() {
    let _alone = alone();
    let mut window = Window::with_engine();
    assert!(window.harness.find(DETAILS).is_none());
    assert!(window.harness.click("Silnik działa"));
    let popover = window.harness.bounds(DETAILS).expect("the popover is open");
    assert!(popover.x >= 0.0 && popover.y >= 0.0 && popover.right() <= 1280.0 && popover.bottom() <= 800.0);
    window.wait("the details come", |editor| {
        editor.details().hello.is_some() && editor.details().memory.is_some()
    });
    window.harness.settle();
    let hello = window.editor.read(&window.harness.cx).details().hello.clone();
    let hello = hello.expect("the engine has started");
    for part in [
        &hello.engine_version,
        &hello.driver,
        &hello.process_id.to_string(),
        "Vulkan",
        "64 × 64 × 64",
        " MB",
    ] {
        assert!(window.shows(part), "{part} is missing");
    }

    window.harness.press("escape");
    assert!(window.harness.find(DETAILS).is_none(), "Escape closes");
    // A click with the mouse gives a button no focus in WUI. This one is the last in the window.
    window.harness.press("shift-tab enter");
    assert!(window.harness.find(DETAILS).is_some(), "Enter opens");
    window.harness.click_at(Point::new(300.0, 100.0));
    assert!(window.harness.find(DETAILS).is_none(), "a click outside closes");
    window.harness.press("space");
    assert!(window.harness.find(DETAILS).is_some(), "Space opens");

    // The only button with this name, as the engine works.
    assert!(window.harness.click(RESTART));
    window.wait("the engine is a new one", |editor| {
        let new = editor.details().hello.as_ref();
        editor.details().restarts == 1 && new.is_some_and(|new| new.process_id != hello.process_id)
    });
    window.harness.settle();
    assert!(window.shows("na życzenie"), "the reason is shown");
}

#[test]
fn the_details_of_a_hung_engine_open_at_once() {
    let _alone = alone();
    let mut window = Window::with_engine();
    window.wait("the engine introduces itself", |editor| {
        editor.details().hello.is_some()
    });
    window.misbehave(DebugCommand::HangCpu);
    window.wait("the hang is noticed", |editor| {
        *editor.status() == EngineStatus::Unresponsive
    });
    let started = Instant::now();
    assert!(window.harness.click("Silnik nie odpowiada"));
    let took = started.elapsed();
    println!("the popover of a hung engine opened in {took:?}, with all its frames");
    assert!(took < Duration::from_millis(500), "it took {took:?}");
    assert!(window.harness.find(DETAILS).is_some());
    assert!(window.shows("Ostatnie znane wartości"));
    assert!(window.shows("Radeon") || window.shows("Vulkan"), "the last values stay");

    let (times, _) = window.turn_camera(Duration::from_secs(1), |_| false);
    assert_quick("the popover is open and the engine hangs", times);
}

/// What WUI itself needs for the window of the editor, with a new picture from the engine every time.
#[test]
fn drawing_the_window_costs_little() {
    let _alone = alone();
    let mut window = Window::with_engine();
    let gpu = Gpu::headless().expect("there is a GPU");
    let mut renderer = Renderer::headless(&gpu);
    let mut times = [Vec::new(), Vec::new(), Vec::new()];
    for turn in 1..=120 {
        let mut state = *window.editor.read(&window.harness.cx).state();
        let shown = window.editor.read(&window.harness.cx).header().sequence;
        state.camera.yaw += turn as f32 * 0.02;
        window.editor.read(&window.harness.cx).engine().show(state);
        window.wait("no new picture came", |editor| editor.header().sequence > shown);
        let started = Instant::now();
        window.harness.cx.refresh();
        window.harness.settle();
        let laid_out = Instant::now();
        renderer.draw_offscreen(&gpu, window.harness.scene());
        let submitted = Instant::now();
        gpu.wait();
        // The first frames bring the letters and shapes to the GPU.
        if turn > 20 {
            let steps = [laid_out - started, submitted - laid_out, submitted.elapsed()];
            for (times, step) in times.iter_mut().zip(steps) {
                times.push(step.as_secs_f32() * 1000.0);
            }
        }
    }
    let [layout, encoding, waiting] = times.map(|times| Summary::new(&times));
    println!("WUI draws the window on {}, in ms:", gpu.adapter_name());
    println!("describing the window: {layout}");
    println!("commands and the upload of the picture: {encoding}");
    println!("rest of the work of the GPU: {waiting}");
    let sum = layout.median + encoding.median + waiting.median;
    assert!(sum < 16.0, "a frame takes {sum} ms");
}

/// The timeline needs no engine, so the frames are only those the editor asks for.
#[test]
fn keys_are_added_moved_deleted_and_taken_back() {
    let mut window = Window::open(PathBuf::from("no-such-engine"));
    window.harness.settle();
    assert!(window.harness.click("Mały wybuch"));
    let keys = |window: &Window| {
        let project = window.editor.read(&window.harness.cx).project();
        let node = project.graph.first(NodeKind::Emitter).expect("the preset has one");
        let keys = node.value(Param::Strength).expect("emitters have it").keys();
        keys.iter().map(|key| key.frame).collect::<Vec<_>>()
    };
    let at = |area: Rect, frame: f32| {
        Point::new(
            area.x + 12.0 + frame / 149.0 * (area.width - 24.0),
            area.y + area.height / 2.0,
        )
    };
    let before = keys(&window);
    let ruler = window.harness.bounds("Linijka klatek").expect("a ruler");
    window.harness.drag(at(ruler, 5.0), at(ruler, 40.0));
    window.harness.settle();
    let state = *window.editor.read(&window.harness.cx).state();
    assert_eq!((state.seek_frame, state.is_playing()), (40, false));

    assert!(window.harness.click("Dodaj klucz: Intensywność"));
    window.harness.settle();
    assert!(keys(&window).contains(&40));
    let track = window
        .harness
        .bounds("Ścieżka: Emiter · Intensywność")
        .expect("a track");
    window.harness.drag(at(track, 40.0), at(track, 60.0));
    window.harness.settle();
    assert!(keys(&window).contains(&60) && !keys(&window).contains(&40));
    assert!(window.harness.click("Beziera"));
    assert!(window.harness.click("Krzywa"));
    window.harness.settle();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
    std::fs::create_dir_all(&folder).expect("made");
    window
        .harness
        .save_snapshot(&folder.join("test-krzywa.png"))
        .expect("drawn");
    window.harness.press("delete");
    assert_eq!(keys(&window), before);
    // The last three changes: deleted, bent and moved.
    for _ in 0..3 {
        window.harness.press("cmd-z");
    }
    assert!(keys(&window).contains(&40), "{:?}", keys(&window));
    window.harness.press("cmd-z");
    assert_eq!(keys(&window), before);
    window.harness.press("cmd-shift-z");
    assert!(keys(&window).contains(&40));
}

#[test]
fn nodes_are_connected_deleted_saved_and_opened() {
    let mut window = Window::open(PathBuf::from("no-such-engine"));
    window.harness.settle();
    let project = |window: &Window| window.editor.read(&window.harness.cx).project().clone();
    let count = |window: &Window| {
        let graph = project(window).graph;
        (graph.nodes().len(), graph.links().len())
    };
    // The place of the first port on the left or right side of a node.
    let port = |window: &Window, node: &str, is_output: bool| {
        let bounds = window.harness.bounds(&format!("Node: {node}")).expect("a node");
        let zoom = bounds.width / 160.0;
        let x = if is_output { bounds.x + bounds.width } else { bounds.x };
        Point::new(x, bounds.y + 42.0 * zoom)
    };
    let start = project(&window);
    let (nodes, links) = count(&window);
    let (out, emitter) = (port(&window, "Szum", true), port(&window, "Emiter", false));

    let nowhere = Point::new(emitter.x - 5.0, emitter.y + 70.0);
    window.harness.drag(emitter, nowhere);
    assert_eq!(count(&window), (nodes, links - 1), "a link that is pulled off is gone");
    window.harness.drag(out, port(&window, "Render", false));
    assert_eq!(count(&window), (nodes, links - 1), "a shape does not fit to a picture");
    window.harness.drag(out, emitter);
    assert_eq!(count(&window), (nodes, links));
    assert!(window.harness.click("Cofnij") && window.harness.click("Cofnij"));
    assert_eq!(project(&window), start);

    let before = window.harness.bounds("Node: Szum").expect("a node");
    let hold = Point::new(before.x + 60.0, before.y + 8.0);
    window.harness.drag(hold, Point::new(hold.x + 30.0, hold.y + 40.0));
    let after = window.harness.bounds("Node: Szum").expect("a node");
    assert!((after.x - before.x - 30.0).abs() < 1.0 && (after.y - before.y - 40.0).abs() < 1.0);
    window.harness.press("delete");
    assert_eq!(count(&window), (nodes - 1, links - 2));
    assert!(window.harness.click("Dodaj node"));
    window.harness.settle();
    assert!(window.harness.click("Szum"), "the menu has all kinds");
    window.harness.settle();
    assert_eq!(count(&window), (nodes, links - 2));

    let folder = std::env::temp_dir().join(format!("effectcore-nodes-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("made");
    let file = folder.join("test.effectcore");
    let changed = project(&window);
    // Another effect must not take the changes away without a question.
    assert!(window.harness.click("Mały wybuch"));
    window.harness.settle();
    assert_eq!(project(&window), changed);
    assert!(window.harness.click("Anuluj"));
    let target = file.clone();
    window
        .editor
        .update(&mut window.harness.cx, |editor, cx| editor.save_to(target, cx));
    window.wait("nothing is saved", |_| file.exists());
    window.harness.wait_until(PATIENCE, |cx| !cx.is_busy());
    window.harness.settle();
    assert!(window.harness.click("Mały wybuch"));
    window.harness.settle();
    assert!(project(&window) != changed, "saved changes need no question");
    window
        .editor
        .update(&mut window.harness.cx, |_, cx| Editor::open_file(file.clone(), cx));
    window.wait("nothing is opened", |editor| *editor.project() == changed);

    // Another program, such as an agent, writes the file: the editor follows, but keeps changes that are not saved.
    let write = |preset: Preset| {
        let json = Project::from(preset).to_json().expect("text");
        std::fs::write(&file, json).expect("written");
    };
    write(Preset::Smoke);
    window.wait("the change is not seen", |editor| {
        *editor.project() == Preset::Smoke.into()
    });
    assert!(window.harness.click("Dodaj node"));
    window.harness.settle();
    assert!(window.harness.click("Szum"));
    window.harness.settle();
    let mine = project(&window);
    write(Preset::SmallExplosion);
    let end = Instant::now() + Duration::from_millis(1500);
    window
        .harness
        .wait_until(Duration::from_secs(2), |_| Instant::now() > end);
    assert_eq!(project(&window), mine, "changes are lost");
    std::fs::remove_dir_all(&folder).expect("removed");
}

/// A quarter of a frame at 75 Hz; layout and painting take about a third of that. The median does not mind other
/// programs.
#[test]
fn a_frame_of_the_window_is_little_work() {
    let _alone = alone();
    let mut window = Window::open(PathBuf::from("no-such-engine"));
    window.harness.settle();
    let mut times = Vec::new();
    for _ in 0..500 {
        window.editor.update(&mut window.harness.cx, |_, cx| cx.notify());
        let started = Instant::now();
        drop(window.harness.cx.draw());
        times.push(started.elapsed().as_secs_f32() * 1000.0);
    }
    let times = Summary::new(&times);
    println!("drawing the window: {times} ms (median | 99th percentile | maximum)");
    if !cfg!(debug_assertions) {
        assert!(times.median < 3.3, "drawing the window takes too long: {times}");
    }
}

#[test]
fn a_missing_engine_gives_a_message_and_another_try() {
    let mut window = Window::open(PathBuf::from("no-such-engine"));
    window.wait("no message came", |editor| {
        matches!(editor.status(), EngineStatus::Failed(_))
    });
    assert!(window.harness.click(RESTART));
}

#[test]
fn the_engine_ends_with_the_editor() {
    let _alone = alone();
    let name = format!("Local\\EffectCore-test-end-{}", std::process::id());
    let link = AppLink::create(&name).expect("created");
    let signal = format!("{name}-app");
    let _signal = Signal::create(&signal).expect("created");
    let mut engine = Command::new(env!("CARGO_BIN_EXE_effectcore-engine"))
        .args([&name, &signal, "fast"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("started");
    let started = Instant::now();
    while link.heartbeat() == 0 {
        assert!(started.elapsed() < PATIENCE, "the engine does not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    // What the system does when the process of the editor is gone.
    drop(engine.stdin.take());
    let closed = Instant::now();
    while engine.try_wait().expect("still ours").is_none() {
        if closed.elapsed() > Duration::from_secs(5) {
            engine.kill().expect("killed");
            panic!("the engine outlives the editor");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_export_does_not_disturb_the_window() {
    let _alone = alone();
    let folder = std::env::temp_dir().join(format!("effectcore-export-tab-{}", std::process::id()));
    let files = || std::fs::read_dir(&folder).map_or(0, Iterator::count);
    let mut window = Window::with_engine();
    window.harness.settle();
    for label in ["Eksport", "16", "32³"] {
        assert!(window.harness.click(label), "there is no {label}");
        window.harness.settle();
    }
    let export = |window: &mut Window| {
        let folder = folder.clone();
        window
            .editor
            .update(&mut window.harness.cx, |editor, cx| editor.export_to(folder, cx));
        window.wait("the export does not start", |editor| editor.export_progress().is_some());
    };
    let wait_for_end = |window: &mut Window| {
        window.wait("the export does not end", |editor| editor.export_result().is_some());
        let editor = window.editor.read(&window.harness.cx);
        editor.export_result().expect("there").clone().expect("it works")
    };

    export(&mut window);
    let (busy, _) = window.turn_camera(Duration::from_secs(2), |_| false);
    assert_quick("an export runs", busy);
    window.harness.settle();
    assert!(window.harness.click("Przerwij eksport"), "there is a button to cancel");
    assert!(wait_for_end(&mut window).starts_with("Przerwano"));
    assert_eq!(files(), 0, "a cancelled export leaves nothing");

    export(&mut window);
    assert!(wait_for_end(&mut window).starts_with("Gotowe"));
    assert_eq!(files(), 2);

    // The files are there now, so the next one has to ask.
    window.harness.settle();
    assert!(window.harness.click("Eksportuj"));
    let started = Instant::now();
    while window.harness.find("Zastąp").is_none() && started.elapsed() < PATIENCE {
        window.harness.wait(Duration::from_millis(50));
        window.harness.settle();
    }
    assert!(window.harness.click("Zastąp"), "there is a question");
    assert!(wait_for_end(&mut window).starts_with("Gotowe"));
    std::fs::remove_dir_all(&folder).expect("removed");
}

#[test]
fn a_flipbook_does_not_disturb_the_window() {
    let _alone = alone();
    let folder = std::env::temp_dir().join(format!("effectcore-flipbook-tab-{}", std::process::id()));
    let mut window = Window::with_engine();
    // High enough for the whole panel.
    window.harness.resize(Size::new(1400.0, 1100.0));
    window.harness.settle();
    for label in ["Eksport", "Flipbook (PNG)", "4×4", "1024", "Pokaż podgląd"] {
        assert!(window.harness.click(label), "there is no {label}");
        window.harness.settle();
    }
    let (busy, _) = window.turn_camera(Duration::from_secs(2), |_| false);
    assert_quick("a sheet is made", busy);
    window.wait("there is no sheet", effectcore_app::Editor::shows_sheet);
    window.harness.settle();
    assert!(window.harness.find("Podgląd arkusza").is_some());

    assert!(window.harness.click("Arkusz i klatki"));
    window.editor.update(&mut window.harness.cx, |editor, cx| {
        editor.export_to(folder.clone(), cx);
    });
    window.wait("the export does not end", |editor| editor.export_result().is_some());
    let result = window
        .editor
        .read(&window.harness.cx)
        .export_result()
        .expect("there")
        .clone();
    assert!(result.expect("it works").starts_with("Gotowe"));
    let count = |folder: &std::path::Path| std::fs::read_dir(folder).expect("there").count();
    assert_eq!(count(&folder), 3, "the sheet, its description and a folder");
    let singles = std::fs::read_dir(&folder)
        .expect("there")
        .flatten()
        .map(|entry| entry.path());
    let singles = singles.filter(|path| path.is_dir()).map(|folder| count(&folder));
    assert_eq!(singles.sum::<usize>(), 16);
    std::fs::remove_dir_all(&folder).expect("removed");
}
