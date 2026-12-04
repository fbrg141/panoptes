//! Claude Code adapter: one `claude -p` process per open session.
//!
//! Claude Code is Panoptes' second harness, and deliberately a thin one: chat,
//! streamed text, tool calls, history, resume and abort. Everything a session
//! can do here is expressed in the neutral types of `panoptes-harness`, so
//! nothing about Claude Code reaches the app, the service or the store.
//!
//! Claude Code's own permission settings decide every tool call; headless it
//! denies rather than asking the host, so this adapter never asks for an
//! approval. Model choice, thinking levels and slash commands are the user's
//! Claude Code settings, and a session reports them as unsupported by leaving
//! the trait's defaults alone.

pub mod locate;
pub mod map;
pub mod sessions;

pub use locate::{ClaudeInstall, config_dir, locate, project_dir, projects_dir, session_file};
