//! What the EffectCore editor and its engine say to each other.
//!
//! The two are separate processes that share one block of memory, created by the editor for every start of the engine:
//!
//! - The editor publishes its whole [`EngineState`] through a [triple buffer](Producer). A newer state takes the place
//!   of an older one that was not read yet, so commands never queue up and never wait for an answer.
//! - The engine publishes finished frames the same way in the other direction.
//! - A heartbeat, counted up by the loop of the engine, tells the editor that the engine still works.
//!
//! No side can make the other one wait: every exchange is a single atomic swap.

#![warn(clippy::panic, clippy::expect_used)]

mod link;
mod message;
mod process;
mod shared_memory;
mod triple_buffer;

pub use link::{AppLink, EngineLink, Frame, MAX_PLAN};
pub use message::{Camera, DebugCommand, EngineState, FrameHeader, Hello, Problem, USUAL_MEMORY_LIMIT};
pub use process::{is_minimized, memory_of, prefer_this_thread, thread_cycles};
pub use shared_memory::{SharedMemory, Signal};
pub use triple_buffer::{Consumer, Producer, TripleBufferLayout};

/// Counted up whenever the layout of the shared memory or the meaning of a message changes.
pub const PROTOCOL_VERSION: u32 = 5;

/// Largest width of a frame in pixels.
pub const MAX_WIDTH: u32 = 3840;

/// Largest height of a frame in pixels.
pub const MAX_HEIGHT: u32 = 2160;

/// Why the two processes could not be connected.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The system refused to create or open something shared.
    #[error("{action} failed")]
    System {
        /// What was tried.
        action: &'static str,
        /// The answer of the system.
        source: std::io::Error,
    },
    /// The other process was built from another version of EffectCore.
    #[error("the editor speaks version {found} of the protocol, the engine version {PROTOCOL_VERSION}")]
    Version {
        /// The version found in the shared memory.
        found: u32,
    },
    /// The memory was not made by EffectCore.
    #[error("the shared memory does not belong to EffectCore")]
    Foreign,
}
