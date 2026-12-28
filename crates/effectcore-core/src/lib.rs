//! What an effect is: nodes with parameters, the links between them, and keys that change parameters over time.
//!
//! The editor changes a [`Graph`] and compiles it into a [`Plan`]. The engine gets the plan and asks it for the
//! [`Settings`] of every frame, so it knows nothing about nodes, and a constant and a keyed parameter are the same to
//! it.

#![warn(clippy::panic, clippy::expect_used)]

mod curve;
mod export;
mod graph;
mod node;
mod plan;
mod preset;
mod project;
mod review;

pub use curve::{Handle, Interpolation, Key, Value};
pub use export::{
    ExportEffect, ExportEvent, ExportJob, ExportOptions, FlipbookOptions, Look, Playing, View, VolumeOptions, file_name,
};
pub use graph::{Graph, Link, LinkError, Node, NodeId};
pub use node::{Affects, NodeKind, Param, ParamKind, ParamSpec, PortType};
pub use plan::{
    CombustionSettings, EmitterSettings, ForceSettings, Form, GroundSettings, LightSettings, MAX_EMITTERS, MAX_FORCES,
    MAX_PARTICLES, ParticleSettings, Plan, PlanError, RenderSettings, Settings, ShapeSettings, SimulationSettings,
    Timeline,
};
pub use preset::{Preset, PresetGroup};
pub use project::{Project, ProjectError};
pub use review::review;
