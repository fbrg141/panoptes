//! Translating Claude Code's records into the neutral harness types.
//!
//! Two readers share this code: the live stream the CLI writes while a session
//! runs, and the session file it appends to. Both produce ids and tool calls
//! the same way, so a window that reloads its history shows exactly what it
//! streamed.

mod content;
mod history;
mod live;
mod message;
mod tools;

pub(crate) use content::text_of;
pub use history::{history, rows};
pub use live::EventMapper;
pub(crate) use live::INTERRUPT_MARKER;
pub(crate) use message::iso_millis;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;
