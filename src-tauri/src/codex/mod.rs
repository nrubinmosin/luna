//! Everything that knows Codex: how a session is started, Luna's status
//! hooks for a chat, its GitHub releases, `config.toml`, project trust, the
//! ChatGPT usage endpoint, and the rollout files a session writes.

pub mod cli;
pub mod compact;
pub mod config;
pub mod defaults;
pub(crate) mod environment;
pub mod hooks;
pub mod launch;
pub mod limits;
pub mod models;
pub(crate) mod project_hooks;
mod rules;
pub mod session;
pub(crate) mod snapshot;
pub mod trust;
