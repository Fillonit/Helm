//! Helm engine: store, event bus, worktree manager, engine facade.

pub mod adapters;
pub mod bus;
pub mod checkpoint;
pub mod codex_models;
pub mod commands;
pub mod config;
pub mod engine;
pub mod error;
pub mod git;
pub(crate) mod runtime;
pub mod store;
pub mod worktree;
pub use adapters::AdapterMsg;
pub use bus::EventBus;
pub use config::{AgentDef, HelmConfig};
pub use engine::Engine;
pub use error::CoreError;
pub use store::Store;
pub use worktree::WorktreeManager;
