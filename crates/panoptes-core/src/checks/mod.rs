//! The checks a repository already runs on itself, read from its files.
//!
//! [`discover`] reads a repository's manifests (`package.json`, `Cargo.toml`,
//! `Makefile`, `pyproject.toml`, `go.mod`) and never runs anything.

pub mod discover;

pub use discover::{CheckRequest, CheckSource, DiscoveredCheck, FileTree, discover};

/// The kind of fact a manifest command answers.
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
