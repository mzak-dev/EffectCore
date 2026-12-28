use std::collections::VecDeque;
use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use effectcore_core::Plan;
use effectcore_protocol::{AppLink, DebugCommand, EngineState, FrameHeader, Hello, Signal, is_minimized, memory_of};
use wui::scene::{ImageData, ImageStream};

/// Without a heartbeat for this long the engine counts as hung.
const SILENCE: Duration = Duration::from_secs(2);
/// Time for opening the graphics card and compiling shaders, before the first heartbeat.
const START: Duration = Duration::from_secs(90);
/// How often the heartbeat is looked at when nothing else happens.
const LOOK: Duration = Duration::from_millis(50);
/// Time a killed engine gets to disappear before the next one is started anyway.
const FAREWELL: Duration = Duration::from_secs(2);
/// How often the details of the engine are looked at.
const DETAILS: Duration = Duration::from_secs(1);
/// How long the window is minimized before the engine gives its memory back.
const HIDDEN: Duration = Duration::from_secs(30);

/// Which graphics card the engine uses when there are several.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Adapter {
    /// The fastest one.
    #[default]
    Fast,
    /// The one that saves power, which also draws the window.
    Economical,
}

/// How the engine is started.
#[derive(Debug)]
pub struct EngineOptions {
    /// The program of the engine.
    pub program: PathBuf,
    /// Which graphics card it uses.
    pub adapter: Adapter,
    /// Where its messages go.
    pub log: Option<File>,
}

impl EngineOptions {
    /// Options for the engine that lies next to the running program.
    pub fn beside_app() -> Self {
        let mut program = std::env::current_exe().unwrap_or_default();
        program.set_file_name(format!("effectcore-engine{}", std::env::consts::EXE_SUFFIX));
        Self {
            program,
            adapter: Adapter::default(),
            log: None,
        }
    }
}

/// How the engine is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineStatus {
    /// The process was started, but has not opened the graphics card yet.
    Starting,
    /// It works.
    Running {
        /// The graphics card it uses.
        adapter: Arc<str>,
    },
    /// It has not given a sign of life for two seconds.
    Unresponsive,
    /// The process has ended.
    Stopped,
    /// The process could not be started.
    Failed(Arc<str>),
}

/// Why the engine was started again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RestartReason {
    /// It worked, but the user wanted a new one.
    Requested,
    /// It gave no sign of life.
    Unresponsive,
    /// Its process had ended, with this code.
    Stopped(Option<i32>),
    /// It could not be started before.
    Failed,
}

/// What is known about the engine. The values of an engine that no longer answers are the last ones.
#[derive(Debug, Clone, Default)]
pub struct EngineDetails {
    /// What it tells about itself; `None` until it has started.
    pub hello: Option<Hello>,
    /// The version of the protocol it speaks.
    pub protocol: Option<u32>,
    /// Bytes of main memory.
    pub memory: Option<u64>,
    /// When its process was started.
    pub started: Option<Instant>,
    /// Its last sign of life.
    pub last_seen: Option<Instant>,
    /// How often it was started again.
    pub restarts: u32,
    /// Why it was started again the last time.
    pub last_restart: Option<RestartReason>,
}

/// News from the engine.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum EngineEvent {
    /// The status has changed.
    Status(EngineStatus),
    /// Something else about the engine may have changed; comes about once per second.
    Details(EngineDetails),
    /// A new frame. The next one comes after [`Engine::frame_shown`].
    Frame {
        /// The pixels, ready to draw.
        image: Arc<ImageData>,
        /// Size and timings.
        header: FrameHeader,
        /// Time since the state it shows was sent to the engine.
        latency: Duration,
    },
}

/// Why the thread that watches the engine could not be started.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartError {
    /// The signal that wakes the thread could not be made.
    #[error("the engine cannot be watched")]
    Signal(#[from] effectcore_protocol::Error),
    /// The system started no thread.
    #[error("the thread that watches the engine could not be started")]
    Thread(#[from] std::io::Error),
}

enum Order {
    Show(EngineState),
    Play(Box<Plan>),
    Misbehave(DebugCommand),
    Restart,
    Quit,
}

/// The engine as the window sees it. No method ever waits.
#[derive(Debug)]
pub struct Engine {
    orders: Sender<Order>,
    wake: Arc<Signal>,
    is_frame_pending: Arc<AtomicBool>,
}

impl Engine {
    /// Starts the engine and a thread that watches it. `deliver` is called on that thread.
    ///
    /// # Errors
    ///
    /// Returns an error when the thread cannot be started. Problems with the engine itself arrive as a status.
    pub fn start(
        options: EngineOptions,
        state: EngineState,
        plan: Option<&Plan>,
        deliver: impl Fn(EngineEvent) + Send + 'static,
    ) -> Result<Self, StartError> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("Local\\EffectCore-{}-{number}", std::process::id());
        let wake = Arc::new(Signal::create(&name)?);
        let is_frame_pending = Arc::new(AtomicBool::new(false));
        let (orders, inbox) = unbounded();
        let supervisor = Supervisor {
            options,
            name,
            launches: 0,
            state,
            plan: plan.map(encode),
            last_frame: None,
            inbox,
            wake: Arc::clone(&wake),
            is_frame_pending: Arc::clone(&is_frame_pending),
            stream: ImageStream::new(),
            status: None,
            details: EngineDetails::default(),
            detailed: Instant::now(),
            minimized: None,
            exit_code: None,
            deliver,
        };
        std::thread::Builder::new()
            .name("effectcore-supervisor".to_owned())
            .spawn(move || supervisor.run())?;
        Ok(Self {
            orders,
            wake,
            is_frame_pending,
        })
    }

    fn order(&self, order: Order) {
        if self.orders.send(order).is_err() {
            tracing::error!("nobody watches the engine anymore");
        }
        self.wake.set();
    }

    /// Tells the engine what to show, in place of everything it has not begun yet.
    pub fn show(&self, state: EngineState) {
        self.order(Order::Show(state));
    }

    /// Gives the engine another effect.
    pub fn play(&self, plan: Plan) {
        self.order(Order::Play(Box::new(plan)));
    }

    /// Makes the engine misbehave.
    pub fn misbehave(&self, command: DebugCommand) {
        self.order(Order::Misbehave(command));
    }

    /// Ends the engine, however it is doing, and starts a new one with the current state.
    pub fn restart(&self) {
        self.order(Order::Restart);
    }

    /// Asks for the next frame, once the last one was drawn.
    pub fn frame_shown(&self) {
        if self.is_frame_pending.swap(false, Ordering::Release) {
            self.wake.set();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Nobody waits for the end. Should this process be faster, the engine ends with its standard input.
        let _ = self.orders.send(Order::Quit);
        self.wake.set();
    }
}

/// A started engine.
struct Process {
    link: AppLink,
    child: Child,
    hello: Option<Hello>,
    heartbeat: u64,
    last_beat: Instant,
    /// When the states were sent that no frame has shown yet.
    sent: VecDeque<(u64, Instant)>,
}

struct Supervisor<F> {
    options: EngineOptions,
    name: String,
    launches: u32,
    state: EngineState,
    /// The effect as the engine reads it.
    plan: Option<Vec<u8>>,
    /// The frame shown last, unless the user has chosen another one since.
    last_frame: Option<u32>,
    inbox: Receiver<Order>,
    wake: Arc<Signal>,
    is_frame_pending: Arc<AtomicBool>,
    stream: ImageStream,
    status: Option<EngineStatus>,
    details: EngineDetails,
    /// When the details were looked at.
    detailed: Instant,
    /// Since when the window is minimized.
    minimized: Option<Instant>,
    /// Of the last process that ended by itself.
    exit_code: Option<i32>,
    deliver: F,
}

impl<F: Fn(EngineEvent)> Supervisor<F> {
    fn run(mut self) {
        let mut process = self.launch();
        loop {
            let mut has_news = false;
            while let Ok(order) = self.inbox.try_recv() {
                match order {
                    Order::Show(state) => {
                        if state.seek_number != self.state.seek_number {
                            self.last_frame = None;
                        }
                        self.state.show(&state);
                        has_news = true;
                    }
                    Order::Play(plan) => {
                        self.plan = Some(encode(&plan));
                        if let Some(process) = &mut process {
                            self.send_plan(process);
                        }
                    }
                    Order::Misbehave(command) => {
                        self.state.set_debug_command(command);
                        has_news = true;
                    }
                    Order::Restart => {
                        if let Some(process) = process.take() {
                            end(process);
                        }
                        self.details.restarts += 1;
                        self.details.last_restart = Some(match &self.status {
                            Some(EngineStatus::Unresponsive) => RestartReason::Unresponsive,
                            Some(EngineStatus::Stopped) => RestartReason::Stopped(self.exit_code),
                            Some(EngineStatus::Failed(_)) => RestartReason::Failed,
                            _ => RestartReason::Requested,
                        });
                        process = self.launch();
                        has_news = false;
                    }
                    Order::Quit => {
                        if let Some(process) = process.take() {
                            end(process);
                        }
                        return;
                    }
                }
            }
            if let Some(running) = &mut process {
                if self.detailed.elapsed() >= DETAILS {
                    has_news |= self.look_at_window();
                }
                if has_news {
                    self.send(running);
                }
                let status = self.check(running);
                if self.status.as_ref() != Some(&status) || self.detailed.elapsed() >= DETAILS {
                    self.look_closer(running);
                }
                self.pass_frame(running);
                if status == EngineStatus::Stopped {
                    process = None;
                }
                self.report(status);
            }
            self.wake.wait(LOOK);
        }
    }

    /// Starts a process with fresh shared memory and the current state.
    fn launch(&mut self) -> Option<Process> {
        self.launches += 1;
        self.state.clear_debug_command();
        if let Some(frame) = self.last_frame {
            self.state.seek_frame = frame;
        }
        self.details = EngineDetails {
            started: Some(Instant::now()),
            restarts: self.details.restarts,
            last_restart: self.details.last_restart,
            ..EngineDetails::default()
        };
        (self.deliver)(EngineEvent::Details(self.details.clone()));
        match self.try_launch() {
            Ok(mut process) => {
                self.send_plan(&mut process);
                self.send(&mut process);
                self.report(EngineStatus::Starting);
                Some(process)
            }
            Err(error) => {
                tracing::error!(%error, program = %self.options.program.display(), "the engine could not be started");
                self.report(EngineStatus::Failed(error.to_string().into()));
                None
            }
        }
    }

    fn try_launch(&self) -> Result<Process, Box<dyn std::error::Error>> {
        let name = format!("{}-{}", self.name, self.launches);
        let link = AppLink::create(&name)?;
        let mut command = Command::new(&self.options.program);
        command
            .args([&name, &self.name])
            .arg(match self.options.adapter {
                Adapter::Fast => "fast",
                Adapter::Economical => "economical",
            })
            // Stays open as long as this process lives, so that the engine never outlives it.
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        if let Some(log) = &self.options.log {
            command.stderr(log.try_clone()?);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // An engine that needs every core still leaves the window its share.
            command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        Ok(Process {
            link,
            child: command.spawn()?,
            hello: None,
            heartbeat: 0,
            last_beat: Instant::now(),
            sent: VecDeque::new(),
        })
    }

    fn send_plan(&self, process: &mut Process) {
        if let Some(plan) = &self.plan
            && !process.link.send_plan(plan)
        {
            tracing::error!(bytes = plan.len(), "the effect is too large for the engine");
        }
    }

    fn send(&mut self, process: &mut Process) {
        self.state.sequence += 1;
        process.link.send(&self.state);
        process.sent.push_back((self.state.sequence, Instant::now()));
        // States may be sent for a long time without a frame, when the engine hangs.
        if process.sent.len() > 1000 {
            process.sent.pop_front();
        }
    }

    /// Hands the newest frame to the window, unless it has not drawn the last one yet.
    fn pass_frame(&mut self, process: &mut Process) {
        if self.is_frame_pending.load(Ordering::Acquire) {
            return;
        }
        let Some(frame) = process.link.take_frame() else { return };
        let header = frame.header;
        let Some(image) = self.stream.frame(header.width, header.height, frame.pixels.to_vec()) else {
            return;
        };
        let mut latency = Duration::ZERO;
        while let Some((_, time)) = process.sent.pop_front_if(|(sequence, _)| *sequence <= header.sequence) {
            latency = time.elapsed();
        }
        self.last_frame = Some(header.frame);
        self.is_frame_pending.store(true, Ordering::Release);
        (self.deliver)(EngineEvent::Frame { image, header, latency });
    }

    fn check(&mut self, process: &mut Process) -> EngineStatus {
        match process.child.try_wait() {
            Ok(None) => {}
            Ok(Some(code)) => {
                tracing::warn!(%code, "the engine has ended");
                self.exit_code = code.code();
                return EngineStatus::Stopped;
            }
            Err(error) => tracing::warn!(%error, "the engine could not be looked at"),
        }
        let heartbeat = process.link.heartbeat();
        if heartbeat != process.heartbeat {
            process.heartbeat = heartbeat;
            process.last_beat = Instant::now();
        }
        let silence = process.last_beat.elapsed();
        if process.hello.is_none() {
            process.hello = process.link.hello();
        }
        match &process.hello {
            None if silence < START => EngineStatus::Starting,
            Some(hello) if silence < SILENCE => EngineStatus::Running {
                adapter: hello.adapter.as_str().into(),
            },
            _ => EngineStatus::Unresponsive,
        }
    }

    /// Whether the engine has to know that the window was hidden or came back.
    fn look_at_window(&mut self) -> bool {
        self.minimized = is_minimized().then(|| self.minimized.unwrap_or_else(Instant::now));
        let is_hidden = self.minimized.is_some_and(|since| since.elapsed() >= HIDDEN);
        let is_new = is_hidden != self.state.is_hidden();
        self.state.set_hidden(is_hidden);
        is_new
    }

    /// Collects what is known about the engine. Asks the system and the shared memory, never the engine.
    fn look_closer(&mut self, process: &Process) {
        self.detailed = Instant::now();
        self.details.hello.clone_from(&process.hello);
        self.details.protocol = process.link.engine_protocol();
        self.details.memory = memory_of(&process.child).or(self.details.memory);
        self.details.last_seen = process.hello.is_some().then_some(process.last_beat);
        (self.deliver)(EngineEvent::Details(self.details.clone()));
    }

    fn report(&mut self, status: EngineStatus) {
        if self.status.as_ref() != Some(&status) {
            tracing::info!(?status, "the engine");
            self.status = Some(status.clone());
            (self.deliver)(EngineEvent::Status(status));
        }
    }
}

fn encode(plan: &Plan) -> Vec<u8> {
    serde_json::to_vec(plan).unwrap_or_else(|error| {
        tracing::error!(%error, "the effect cannot be written");
        Vec::new()
    })
}

/// Kills a process and waits a moment for it, so that two engines do not share the graphics card.
fn end(mut process: Process) {
    if let Err(error) = process.child.kill() {
        tracing::warn!(%error, "the engine could not be killed");
    }
    let killed = Instant::now();
    while matches!(process.child.try_wait(), Ok(None)) {
        if killed.elapsed() > FAREWELL {
            tracing::error!("the engine does not end");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
