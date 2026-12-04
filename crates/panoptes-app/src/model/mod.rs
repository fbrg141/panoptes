//! Pure state and logic the views render, testable without a window.

pub mod composer;
pub mod conversation;
pub mod diagnostics;
pub mod diff;
pub mod format;
pub mod notify;
pub mod palette;
pub mod panes;
pub mod picker;
pub mod review;
pub mod shortcuts;
pub mod sidebar;
#[cfg(test)]
pub(crate) mod test_support;
pub mod turns;
pub mod undo;
pub mod usage;
pub mod worktrees;
