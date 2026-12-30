//! `auraforge-engine` — Lock-Free 4-Controller Supervisor, Competitive Pro Gyro Mapper,
//! DualSense Edge Paddle Layer, and Profile Migration Engine.

pub mod mapper;
pub mod profiles;
pub mod supervisor;

pub use arc_swap::ArcSwap;
pub use supervisor::{
    DiagnosticGrade, EngineCommand, EngineSupervisor, EngineUiSnapshot, SlotSnapshot,
    StickCalibCommand,
};

pub const CRATE_READY: bool = true;