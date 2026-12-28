//! The EffectCore editor.
//!
//! The window never talks to the engine itself: the [`Engine`] is watched by a thread that starts it, reads its frames
//! and notices when it stops answering. The window sends that thread messages and gets messages back, so nothing the
//! engine does can hold it up.

#![warn(clippy::panic, clippy::expect_used)]

pub mod bench;
mod details;
mod editor;
mod exporter;
mod history;
mod preferences;
mod supervisor;
mod theme;

pub use editor::{Editor, EditorOptions};
pub use supervisor::{
    Adapter, Engine, EngineDetails, EngineEvent, EngineOptions, EngineStatus, RestartReason, StartError,
};
