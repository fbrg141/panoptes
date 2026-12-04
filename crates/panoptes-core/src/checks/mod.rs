//! Silent claim checks: a claim the agent makes about its own work, checked
//! against the exact tree of the turn that made it.
//!
//! A claim asserts one of four kinds of fact: the tests pass, it builds, the
//! lint is clean, or the types check. Panoptes answers a claim with the
//! repository's own command for that kind, found by [`discover()`] with no
//! setup from the user, and runs it on the turn's tree. A claim that holds
//! shows nothing; so does a claim no command can answer.
//!
//! This module root holds the vocabulary the steps share. Discovery reads a
//! repository tree and never runs anything; [`run`] puts a turn's tree on disk
//! and runs the discovered command there. The store row that records the answer
//! arrives in a later step.

pub mod discover;
pub mod run;

pub use discover::{CheckRequest, CheckSource, DiscoveredCheck, FileTree, discover};
pub use run::{CheckOutcome, CheckResult, CheckRunner, CheckTarget, Unavailable};

/// The kind of fact a claim asserts, and therefore the kind of check that
/// can confirm it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CheckKind {
    Tests,
    Build,
    Lint,
    Typecheck,
}

impl CheckKind {
    /// Every kind. Discovery considers them in this order when it asks a
    /// manifest, so a command's position is stable across builds.
    pub const ALL: [CheckKind; 4] = [
        CheckKind::Tests,
        CheckKind::Build,
        CheckKind::Lint,
        CheckKind::Typecheck,
    ];

    /// The stable name of the kind. It is the section name in a repository's
    /// override file, so a name that has shipped is never renamed.
    pub const fn name(self) -> &'static str {
        match self {
            CheckKind::Tests => "tests",
            CheckKind::Build => "build",
            CheckKind::Lint => "lint",
            CheckKind::Typecheck => "typecheck",
        }
    }

    /// The name this kind's check has inside a manifest: the `package.json`
    /// script and the `Makefile` target that answer it.
    pub const fn script_name(self) -> &'static str {
        match self {
            CheckKind::Tests => "test",
            CheckKind::Build => "build",
            CheckKind::Lint => "lint",
            CheckKind::Typecheck => "typecheck",
        }
    }

    /// The kind named `name`, or `None` for a name this build does not know.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|kind| kind.name() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_round_trips_through_its_stable_name() {
        for kind in CheckKind::ALL {
            assert_eq!(CheckKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(CheckKind::from_name("tests"), Some(CheckKind::Tests));
        assert_eq!(CheckKind::from_name("coverage"), None);
        assert_eq!(CheckKind::from_name(""), None);
    }

    #[test]
    fn a_script_name_is_the_singular_manifest_name_of_the_kind() {
        assert_eq!(CheckKind::Tests.name(), "tests");
        assert_eq!(CheckKind::Tests.script_name(), "test");
        for kind in [CheckKind::Build, CheckKind::Lint, CheckKind::Typecheck] {
            assert_eq!(kind.name(), kind.script_name());
        }
    }
}
