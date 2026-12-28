use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::message::RawHello;
use crate::shared_memory::{SharedMemory, Signal};
use crate::triple_buffer::{Consumer, Producer, TripleBufferLayout};
use crate::{EngineState, Error, FrameHeader, Hello, MAX_HEIGHT, MAX_WIDTH, PROTOCOL_VERSION};

/// "EFCO"
const MAGIC: u32 = 0x4546_434f;

// Every number that is written often has a cache line of its own.
const MAGIC_AT: usize = 0;
const VERSION_AT: usize = 4;
/// The version of the engine, which it writes even when it refuses to work with this editor. This place and the ones
/// before it stay the same in all versions.
const ENGINE_VERSION_AT: usize = 8;
const HEARTBEAT_AT: usize = 64;
const READ_SEQUENCE_AT: usize = 72;
const HELLO_AT: usize = 1024;

const STATES: TripleBufferLayout = TripleBufferLayout {
    control: 256,
    slots: 384,
    slot_len: 64,
};
/// The effects, as a length and that many bytes.
const PLANS: TripleBufferLayout = TripleBufferLayout {
    control: 1408,
    slots: 4096,
    slot_len: 256 * 1024,
};
const FRAMES: TripleBufferLayout = TripleBufferLayout {
    control: 320,
    slots: PLANS.end(),
    slot_len: size_of::<FrameHeader>() + MAX_WIDTH as usize * MAX_HEIGHT as usize * 4,
};

const _: () = assert!(STATES.end() <= HELLO_AT && HELLO_AT + size_of::<RawHello>() <= PLANS.control);
const _: () = assert!(size_of::<EngineState>() <= STATES.slot_len);

/// Most bytes of an effect.
pub const MAX_PLAN: usize = PLANS.slot_len - 4;

fn engine_signal(name: &str) -> String {
    format!("{name}-engine")
}

/// A finished frame in the shared memory.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'link> {
    /// Size, number and timings.
    pub header: FrameHeader,
    /// Rows of opaque RGBA pixels.
    pub pixels: &'link [u8],
}

/// The end of the editor.
#[derive(Debug)]
pub struct AppLink {
    memory: Arc<SharedMemory>,
    states: Producer,
    plans: Producer,
    frames: Consumer,
    engine: Signal,
}

impl AppLink {
    /// Creates the shared memory for one start of the engine, under a name nobody else uses.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when the system refuses.
    pub fn create(name: &str) -> Result<Self, Error> {
        let memory = Arc::new(SharedMemory::create(name, FRAMES.end())?);
        STATES.initialize(&memory);
        PLANS.initialize(&memory);
        FRAMES.initialize(&memory);
        memory.atomic_u32(VERSION_AT).store(PROTOCOL_VERSION, Ordering::Relaxed);
        memory.atomic_u32(MAGIC_AT).store(MAGIC, Ordering::Release);
        Ok(Self {
            states: Producer::new(Arc::clone(&memory), STATES),
            plans: Producer::new(Arc::clone(&memory), PLANS),
            frames: Consumer::new(Arc::clone(&memory), FRAMES),
            engine: Signal::create(&engine_signal(name))?,
            memory,
        })
    }

    /// Tells the engine what to show, in place of anything it has not read yet.
    pub fn send(&mut self, state: &EngineState) {
        self.states.slot()[..size_of::<EngineState>()].copy_from_slice(bytemuck::bytes_of(state));
        self.states.publish();
        self.engine.set();
    }

    /// Gives the engine another effect, in place of any it has not read yet. Returns whether it fits.
    pub fn send_plan(&mut self, plan: &[u8]) -> bool {
        let Some(len) = u32::try_from(plan.len()).ok().filter(|_| plan.len() <= MAX_PLAN) else {
            return false;
        };
        let slot = self.plans.slot();
        slot[..4].copy_from_slice(&len.to_le_bytes());
        slot[4..4 + plan.len()].copy_from_slice(plan);
        self.plans.publish();
        self.engine.set();
        true
    }

    /// The newest finished frame, or `None` when there is no new one.
    pub fn take_frame(&mut self) -> Option<Frame<'_>> {
        let bytes = self.frames.take()?;
        // The engine may be waiting for room.
        self.engine.set();
        let (header, pixels) = bytes.split_at(size_of::<FrameHeader>());
        let header: FrameHeader = bytemuck::pod_read_unaligned(header);
        let pixels = pixels.get(..header.pixel_bytes()?)?;
        Some(Frame { header, pixels })
    }

    /// Counted up as long as the main loop of the engine runs; 0 until it has started.
    pub fn heartbeat(&self) -> u64 {
        self.memory.atomic_u64(HEARTBEAT_AT).load(Ordering::Acquire)
    }

    /// The [`EngineState::sequence`] the engine has read last.
    pub fn read_sequence(&self) -> u64 {
        self.memory.atomic_u64(READ_SEQUENCE_AT).load(Ordering::Relaxed)
    }

    /// The version of the protocol the engine speaks, as soon as it has found the shared memory.
    pub fn engine_protocol(&self) -> Option<u32> {
        let version = self.memory.atomic_u32(ENGINE_VERSION_AT).load(Ordering::Relaxed);
        (version != 0).then_some(version)
    }

    /// What the engine tells about itself, once it has started.
    pub fn hello(&self) -> Option<Hello> {
        if self.heartbeat() == 0 {
            return None;
        }
        // SAFETY: the engine writes this only before its first heartbeat, which has been seen.
        let bytes = unsafe { self.memory.bytes(HELLO_AT, size_of::<RawHello>()) };
        let raw: RawHello = bytemuck::pod_read_unaligned(bytes);
        Some(Hello::from(&raw))
    }
}

/// The end of the engine.
#[derive(Debug)]
pub struct EngineLink {
    memory: Arc<SharedMemory>,
    states: Consumer,
    plans: Consumer,
    frames: Producer,
    engine: Signal,
    app: Signal,
}

impl EngineLink {
    /// Opens what the editor has created. `app_signal` is the name of the [`Signal`] that wakes the editor.
    ///
    /// # Errors
    ///
    /// Returns an [`Error`] when it does not exist or comes from another version of the editor.
    pub fn open(name: &str, app_signal: &str) -> Result<Self, Error> {
        // Another version may have made a smaller block, so its version is read before everything is mapped.
        let start = SharedMemory::open(name, HEARTBEAT_AT)?;
        if start.atomic_u32(MAGIC_AT).load(Ordering::Acquire) != MAGIC {
            return Err(Error::Foreign);
        }
        start
            .atomic_u32(ENGINE_VERSION_AT)
            .store(PROTOCOL_VERSION, Ordering::Relaxed);
        let found = start.atomic_u32(VERSION_AT).load(Ordering::Relaxed);
        if found != PROTOCOL_VERSION {
            return Err(Error::Version { found });
        }
        let memory = Arc::new(SharedMemory::open(name, FRAMES.end())?);
        Ok(Self {
            states: Consumer::new(Arc::clone(&memory), STATES),
            plans: Consumer::new(Arc::clone(&memory), PLANS),
            frames: Producer::new(Arc::clone(&memory), FRAMES),
            engine: Signal::open(&engine_signal(name))?,
            app: Signal::open(app_signal)?,
            memory,
        })
    }

    /// Tells the editor that the engine is ready, and what it is. Has to come before the first [`beat`](Self::beat).
    pub fn introduce(&mut self, hello: &Hello) {
        debug_assert_eq!(self.memory.atomic_u64(HEARTBEAT_AT).load(Ordering::Relaxed), 0);
        // SAFETY: the editor reads this only after the first heartbeat, which comes later.
        let bytes = unsafe { self.memory.bytes_mut(HELLO_AT, size_of::<RawHello>()) };
        bytes.copy_from_slice(bytemuck::bytes_of(&RawHello::from(hello)));
        self.beat();
    }

    /// Tells the editor that the engine still works.
    pub fn beat(&self) {
        self.memory.atomic_u64(HEARTBEAT_AT).fetch_add(1, Ordering::Release);
    }

    /// The newest state, or `None` when nothing has changed.
    pub fn take_state(&mut self) -> Option<EngineState> {
        let bytes = self.states.take()?;
        let state: EngineState = bytemuck::pod_read_unaligned(&bytes[..size_of::<EngineState>()]);
        self.memory
            .atomic_u64(READ_SEQUENCE_AT)
            .store(state.sequence, Ordering::Relaxed);
        Some(state)
    }

    /// The newest effect, or `None` when there is no new one.
    pub fn take_plan(&mut self) -> Option<&[u8]> {
        let (len, bytes) = self.plans.take()?.split_first_chunk::<4>()?;
        bytes.get(..u32::from_le_bytes(*len) as usize)
    }

    /// Whether the editor has taken the last frame, so that another one is worth the work.
    pub fn wants_frame(&self) -> bool {
        self.frames.is_taken()
    }

    /// Where the pixels of the next frame go, and [`beat`](Self::beat) for the time until they are there.
    ///
    /// There is room for [`MAX_WIDTH`] × [`MAX_HEIGHT`] × 4 bytes, of which a smaller frame uses the first ones.
    pub fn pixels(&mut self) -> (&mut [u8], impl Fn()) {
        let heartbeat = self.memory.atomic_u64(HEARTBEAT_AT);
        let pixels = &mut self.frames.slot()[size_of::<FrameHeader>()..];
        (pixels, || {
            heartbeat.fetch_add(1, Ordering::Release);
        })
    }

    /// Hands the frame over whose [`pixels`](Self::pixels) were written.
    pub fn publish_frame(&mut self, header: &FrameHeader) {
        self.frames.slot()[..size_of::<FrameHeader>()].copy_from_slice(bytemuck::bytes_of(header));
        self.frames.publish();
        self.app.set();
    }

    /// Sleeps until the editor has news or the time is over.
    pub fn wait(&self, timeout: Duration) {
        self.engine.wait(timeout);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(test: &str) -> (String, String) {
        let name = format!("Local\\EffectCore-test-{test}-{}", std::process::id());
        let app = format!("{name}-app");
        (name, app)
    }

    #[test]
    fn states_and_frames_go_through_and_the_sequence_comes_back() {
        let (name, app_name) = names("link");
        let mut app = AppLink::create(&name).expect("created");
        let wake = Signal::create(&app_name).expect("created");
        let mut engine = EngineLink::open(&name, &app_name).expect("opened");
        assert_eq!((app.heartbeat(), app.hello()), (0, None));
        assert_eq!(app.engine_protocol(), Some(PROTOCOL_VERSION));
        let hello = Hello {
            engine_version: "1.2.3".to_owned(),
            adapter: "Test adapter".to_owned(),
            process_id: 7,
            ..Hello::default()
        };
        engine.introduce(&hello);
        assert_eq!(app.hello(), Some(hello));

        let mut state = EngineState::new(4, 2);
        for sequence in 1..=3 {
            state.sequence = sequence;
            app.send(&state);
        }
        assert_eq!(engine.take_state(), Some(state));
        assert_eq!(engine.take_state(), None);
        assert_eq!(app.read_sequence(), 3);

        assert!(app.take_frame().is_none());
        engine.pixels().0[..32].fill(9);
        let header = FrameHeader {
            number: 1,
            sequence: 3,
            width: 4,
            height: 2,
            ..FrameHeader::default()
        };
        engine.publish_frame(&header);
        assert!(wake.wait(Duration::ZERO), "the editor is woken");
        assert!(!engine.wants_frame());
        let frame = app.take_frame().expect("published");
        assert_eq!((frame.header, frame.pixels), (header, &[9; 32][..]));
        assert!(engine.wants_frame());
    }

    #[test]
    fn the_newest_plan_arrives() {
        let (name, app_name) = names("plan");
        let mut app = AppLink::create(&name).expect("created");
        let _wake = Signal::create(&app_name).expect("created");
        let mut engine = EngineLink::open(&name, &app_name).expect("opened");
        assert_eq!(engine.take_plan(), None);
        assert!(app.send_plan(b"old") && app.send_plan(b"newer"));
        assert_eq!(engine.take_plan(), Some(&b"newer"[..]));
        assert_eq!(engine.take_plan(), None);
        assert!(!app.send_plan(&vec![0; MAX_PLAN + 1]));
    }

    #[test]
    fn a_damaged_header_gives_no_frame() {
        let (name, app_name) = names("damaged");
        let mut app = AppLink::create(&name).expect("created");
        let _wake = Signal::create(&app_name).expect("created");
        let mut engine = EngineLink::open(&name, &app_name).expect("opened");
        engine.publish_frame(&FrameHeader {
            width: u32::MAX,
            height: u32::MAX,
            ..FrameHeader::default()
        });
        assert!(app.take_frame().is_none());
    }

    #[test]
    fn another_version_is_refused() {
        let (name, app_name) = names("version");
        let app = AppLink::create(&name).expect("created");
        app.memory
            .atomic_u32(VERSION_AT)
            .store(PROTOCOL_VERSION + 1, Ordering::Relaxed);
        let error = EngineLink::open(&name, &app_name).expect_err("refused");
        assert!(matches!(error, Error::Version { found } if found == PROTOCOL_VERSION + 1));
        assert_eq!(app.engine_protocol(), Some(PROTOCOL_VERSION), "the editor can tell why");
    }

    #[test]
    fn a_taken_name_is_refused() {
        let (name, _) = names("taken");
        let _first = AppLink::create(&name).expect("created");
        assert!(AppLink::create(&name).is_err());
        let _signal = Signal::create(&format!("{name}-signal")).expect("created");
        assert!(Signal::create(&format!("{name}-signal")).is_err());
    }
}
