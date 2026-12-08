//! Harness-neutral session types. A harness adapter (Pi first) maps its own
//! files onto them, so no harness-specific detail leaks past this crate.

use serde::Serialize;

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
