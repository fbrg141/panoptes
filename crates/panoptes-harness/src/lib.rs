//! Harness-neutral session types. A harness adapter (Pi first) maps its own
//! files onto them, so no harness-specific detail leaks past this crate.

#[cfg(feature = "fixtures")]
pub mod fixtures;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A harness-owned conversation discovered on disk.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredSession {
    #[serde(flatten)]
    pub harness_ref: HarnessRef,
    /// Display name, or the first user message when the session has no name.
    pub title: String,
    /// Creation time, Unix milliseconds.
    pub created_at: i64,
    /// Last activity, Unix milliseconds.
    pub updated_at: i64,
    pub message_count: u32,
    /// Locator of the session this one was forked or cloned from.
    pub parent_locator: Option<String>,
}

/// Identity of a harness-owned session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessRef {
    pub harness: String,
    pub id: String,
    pub locator: String,
    pub cwd: String,
}

/// Whether an agent is working in a session right now. A session is
/// `Running` when its file changed in the last 20 seconds, else `Idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionState {
    Running,
    Idle,
}

/// One agent session, as the app shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    /// The folder the session started in.
    pub cwd: PathBuf,
    /// The session's name, or the first line of its first prompt.
    pub title: String,
    /// How many prompts the user sent (user messages).
    pub prompt_count: u32,
    /// Last change, Unix milliseconds.
    pub updated_at: i64,
    pub state: SessionState,
}

/// Where sessions come from. `scan` returns every session the harness ever
/// recorded, not only recent ones, and should re-read only what changed.
pub trait SessionSource: Send {
    fn scan(&mut self) -> Vec<SessionInfo>;
}
