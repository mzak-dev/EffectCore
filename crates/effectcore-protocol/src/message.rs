use crate::{MAX_HEIGHT, MAX_WIDTH};

/// A camera that circles around the middle of the effect.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Camera {
    /// Angle around the vertical axis in radians.
    pub yaw: f32,
    /// Angle above the horizon in radians.
    pub pitch: f32,
    /// Distance from the middle in meters.
    pub distance: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.22,
            distance: 7.6,
        }
    }
}

/// Something that makes the engine misbehave on purpose, for tests of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DebugCommand {
    /// Never return from the main loop.
    HangCpu,
    /// Give the GPU one piece of work that takes about a second, less than the two after which Windows resets it.
    LongGpuJob,
    /// End the process abnormally.
    Crash,
}

impl DebugCommand {
    const fn to_wire(self) -> u32 {
        match self {
            Self::HangCpu => 1,
            Self::LongGpuJob => 2,
            Self::Crash => 3,
        }
    }

    const fn from_wire(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::HangCpu),
            2 => Some(Self::LongGpuJob),
            3 => Some(Self::Crash),
            _ => None,
        }
    }
}

/// Everything the engine has to know. The editor always sends all of it, so losing an older one loses nothing.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EngineState {
    /// Counted up by the editor with every message; the engine repeats the number of the last one it has read.
    pub sequence: u64,
    /// Width of the frames in pixels.
    pub width: u32,
    /// Height of the frames in pixels.
    pub height: u32,
    /// Where the effect is seen from.
    pub camera: Camera,
    /// The frame to go to when `seek_number` changes.
    pub seek_frame: u32,
    /// Counted up to go to `seek_frame`.
    pub seek_number: u32,
    /// Whether the effect plays, 0 or 1.
    playing: u32,
    debug_command: u32,
    /// Tells two equal debug commands apart.
    debug_number: u32,
    /// Most megabytes on the graphics card for frames that are remembered.
    pub memory_limit: u32,
    /// Whether nobody has seen the window for a while, 0 or 1.
    hidden: u32,
}

/// The [`EngineState::memory_limit`] to begin with.
pub const USUAL_MEMORY_LIMIT: u32 = 2048;

const _: () = assert!(size_of::<EngineState>() == 56);

impl EngineState {
    /// A state for frames of the given size.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            sequence: 0,
            width,
            height,
            camera: Camera::default(),
            seek_frame: 0,
            seek_number: 0,
            playing: 0,
            debug_command: 0,
            debug_number: 0,
            memory_limit: USUAL_MEMORY_LIMIT,
            hidden: 0,
        }
    }

    /// Whether the effect plays.
    pub fn is_playing(&self) -> bool {
        self.playing != 0
    }

    /// Plays or stops where it is.
    pub fn set_playing(&mut self, is_playing: bool) {
        self.playing = u32::from(is_playing);
    }

    /// Whether nobody has seen the window for a while.
    pub fn is_hidden(&self) -> bool {
        self.hidden != 0
    }

    /// Tells the engine whether the window can be seen.
    pub fn set_hidden(&mut self, is_hidden: bool) {
        self.hidden = u32::from(is_hidden);
    }

    /// Goes to a frame.
    pub fn seek(&mut self, frame: u32) {
        self.seek_frame = frame;
        self.seek_number = self.seek_number.wrapping_add(1);
    }

    /// Takes over what `new` shows, but keeps the number of the message, the debug command and whether the window is
    /// hidden.
    pub fn show(&mut self, new: &Self) {
        *self = Self {
            sequence: self.sequence,
            debug_command: self.debug_command,
            debug_number: self.debug_number,
            hidden: self.hidden,
            ..*new
        };
    }

    /// Asks the engine to misbehave once.
    pub fn set_debug_command(&mut self, command: DebugCommand) {
        self.debug_command = command.to_wire();
        self.debug_number = self.debug_number.wrapping_add(1);
    }

    /// Forgets the last debug command, so that a new engine does not repeat it.
    pub fn clear_debug_command(&mut self) {
        self.debug_command = 0;
        self.debug_number = 0;
    }

    /// The debug command, unless `previous` had it already.
    pub fn new_debug_command(&self, previous: Option<&Self>) -> Option<DebugCommand> {
        let is_known = previous.is_some_and(|previous| previous.debug_number == self.debug_number);
        DebugCommand::from_wire(self.debug_command).filter(|_| !is_known)
    }

    /// Whether both states show a frame in the same way.
    pub fn shows_same_as(&self, other: &Self) -> bool {
        (self.width, self.height) == (other.width, other.height) && self.camera == other.camera
    }

    /// Size of the frames, limited to what fits into the shared memory.
    pub fn frame_size(&self) -> (u32, u32) {
        (self.width.clamp(1, MAX_WIDTH), self.height.clamp(1, MAX_HEIGHT))
    }
}

/// What the engine tells about itself when it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hello {
    /// Version of the program.
    pub engine_version: String,
    /// The graphics card.
    pub adapter: String,
    /// The interface to the graphics card, such as Vulkan.
    pub backend: String,
    /// Name and version of the driver.
    pub driver: String,
    /// Number of the process.
    pub process_id: u32,
    /// Cells along each side of the grid for the light.
    pub light_grid_size: u32,
}

/// A [`Hello`] in the shared memory; texts end with a zero or fill their place.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct RawHello {
    process_id: u32,
    light_grid_size: u32,
    padding: [u32; 2],
    engine_version: [u8; 32],
    backend: [u8; 32],
    adapter: [u8; 128],
    driver: [u8; 128],
}

const _: () = assert!(size_of::<RawHello>() == 336);

fn to_place<const LEN: usize>(text: &str) -> [u8; LEN] {
    let mut place = [0; LEN];
    let len = text.floor_char_boundary(LEN);
    place[..len].copy_from_slice(&text.as_bytes()[..len]);
    place
}

fn from_place(place: &[u8]) -> String {
    let len = place.iter().position(|byte| *byte == 0).unwrap_or(place.len());
    String::from_utf8_lossy(&place[..len]).into_owned()
}

impl From<&Hello> for RawHello {
    fn from(hello: &Hello) -> Self {
        Self {
            process_id: hello.process_id,
            light_grid_size: hello.light_grid_size,
            padding: [0; 2],
            engine_version: to_place(&hello.engine_version),
            backend: to_place(&hello.backend),
            adapter: to_place(&hello.adapter),
            driver: to_place(&hello.driver),
        }
    }
}

impl From<&RawHello> for Hello {
    fn from(raw: &RawHello) -> Self {
        Self {
            engine_version: from_place(&raw.engine_version),
            adapter: from_place(&raw.adapter),
            backend: from_place(&raw.backend),
            driver: from_place(&raw.driver),
            process_id: raw.process_id,
            light_grid_size: raw.light_grid_size,
        }
    }
}

/// Stands in front of the pixels of a frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FrameHeader {
    /// Counted up by the engine with every frame.
    pub number: u64,
    /// The [`EngineState::sequence`] this frame shows.
    pub sequence: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Cells of the grid along x, y and z.
    pub grid_size: [u32; 3],
    /// Pieces the work for the GPU was split into.
    pub submissions: u32,
    /// Time from reading the state to finished pixels, in milliseconds.
    pub total_ms: f32,
    /// Time of the longest piece of work for the GPU, in milliseconds.
    pub longest_submission_ms: f32,
    /// Time of all pieces of work for the GPU together, in milliseconds.
    pub gpu_ms: f32,
    /// Frame of the effect it shows.
    pub frame: u32,
    /// Steps the simulation did for its last frame.
    pub substeps: u32,
    /// Time the simulation needed for its last frame, in milliseconds.
    pub simulation_ms: f32,
    /// First of the frames that can be shown without simulating them again.
    pub ready_from: u32,
    /// The frame after the last of them.
    pub ready_to: u32,
    /// Counted up with every plan the engine has read.
    pub plans: u32,
    /// Number of a [`Problem`], 0 for none.
    pub problem: u32,
    /// Megabytes on the graphics card in which frames are remembered.
    pub memory: u32,
    /// Most megabytes for that; less than asked for when the card is full.
    pub memory_limit: u32,
    /// Keeps the pixels behind the header aligned.
    pub padding: [u32; 10],
}

const _: () = assert!(size_of::<FrameHeader>() == 128);

/// Something that is not as it was asked for, although the engine works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Problem {
    /// The graphics card has not enough memory for the grid, so it is smaller.
    SmallerGrid,
    /// The effect could not be read.
    UnreadablePlan,
}

impl FrameHeader {
    /// What went wrong, if anything did.
    pub fn problem(&self) -> Option<Problem> {
        match self.problem {
            1 => Some(Problem::SmallerGrid),
            2 => Some(Problem::UnreadablePlan),
            _ => None,
        }
    }

    /// Tells the editor what went wrong.
    pub fn set_problem(&mut self, problem: Option<Problem>) {
        self.problem = match problem {
            None => 0,
            Some(Problem::SmallerGrid) => 1,
            Some(Problem::UnreadablePlan) => 2,
        };
    }

    /// Bytes of the pixels, or `None` when the size is impossible.
    pub fn pixel_bytes(&self) -> Option<usize> {
        let is_possible = (1..=MAX_WIDTH).contains(&self.width) && (1..=MAX_HEIGHT).contains(&self.height);
        is_possible.then(|| self.width as usize * self.height as usize * 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_way_through_bytes() {
        let mut state = EngineState::new(640, 360);
        state.sequence = 7;
        state.seek(12);
        state.set_debug_command(DebugCommand::LongGpuJob);
        let read: EngineState = bytemuck::pod_read_unaligned(bytemuck::bytes_of(&state));
        assert_eq!(read, state);
        assert_eq!(read.new_debug_command(None), Some(DebugCommand::LongGpuJob));
    }

    #[test]
    fn long_texts_are_cut_between_letters() {
        let hello = Hello {
            engine_version: "ż".repeat(20),
            adapter: format!("x{}", "ż".repeat(100)),
            ..Hello::default()
        };
        let read = Hello::from(&RawHello::from(&hello));
        assert_eq!(read.engine_version, "ż".repeat(16));
        assert_eq!(read.adapter, format!("x{}", "ż".repeat(63)));
    }

    #[test]
    fn a_debug_command_is_carried_out_once_but_can_be_repeated() {
        let mut first = EngineState::new(1, 1);
        first.set_debug_command(DebugCommand::Crash);
        let mut second = first;
        second.sequence += 1;
        assert_eq!(second.new_debug_command(Some(&first)), None);
        second.set_debug_command(DebugCommand::Crash);
        assert_eq!(second.new_debug_command(Some(&first)), Some(DebugCommand::Crash));
        second.clear_debug_command();
        assert_eq!(second.new_debug_command(None), None);
    }

    #[test]
    fn a_ping_does_not_change_the_picture() {
        let first = EngineState::new(10, 10);
        let mut second = first;
        second.sequence = 99;
        assert!(second.shows_same_as(&first));
        second.camera.yaw += 0.1;
        assert!(!second.shows_same_as(&first));
    }

    #[test]
    fn impossible_sizes_are_refused() {
        let mut header = FrameHeader {
            width: 2,
            height: 3,
            ..FrameHeader::default()
        };
        assert_eq!(header.pixel_bytes(), Some(24));
        header.width = MAX_WIDTH + 1;
        assert_eq!(header.pixel_bytes(), None);
        assert_eq!(FrameHeader::default().pixel_bytes(), None);
        assert_eq!(EngineState::new(0, 1 << 30).frame_size(), (1, MAX_HEIGHT));
    }
}
