//! The checks a repository already runs on itself, read from its files.
//! Nothing here runs a process.
//!
//! Scanners ([`ci`], [`hooks`], [`manifests`], [`agents`]) emit raw
//! findings; [`board`] expands script calls through [`scripts`], merges the
//! findings and names them from [`known_tools`]. [`discover`] holds the
//! manifest parsers [`manifests`] wraps.

pub mod agents;
pub mod board;
pub mod ci;
pub mod discover;
pub mod hooks;
pub mod known_tools;
pub mod manifests;
pub mod scripts;

use std::path::Path;

pub use discover::{CheckRequest, CheckSource, DiscoveredCheck, FileTree, discover};

use crate::model::{CheckBoard, CheckScanner};

/// Builds `repo`'s board: runs the hook, CI, agent-instruction and manifest
/// scanners, then merges their findings with [`board::build_board`],
/// reading scripts with [`scripts::ShellScripts`] and aliases with
/// [`manifests::PackageAliases`]. Only reads files.
pub fn scan_repo(repo: &Path) -> CheckBoard {
    let scanners: [&dyn CheckScanner; 4] = [
        &hooks::GitHooks,
        &ci::CiWorkflows,
        &agents::AgentDocs,
        &manifests::ManualChecks,
    ];
    let findings = scanners
        .iter()
        .flat_map(|scanner| scanner.scan(repo))
        .collect();
    board::build_board(
        repo,
        findings,
        &scripts::ShellScripts,
        &manifests::PackageAliases,
    )
}

/// A command line as every scanner and the board compare it: trimmed, a
/// leading `exec` dropped, the script-relative prefixes scripts use to find
/// the repository root (`"$root/`, `$(dirname "$0")/../`) removed, quotes
/// around a single word dropped, arguments that are shell variables (`"$1"`,
/// `$@`) dropped, and whitespace collapsed.
pub fn normalize_command(command: &str) -> String {
    let mut text = command.trim().to_string();
    for prefix in [
        "\"$(dirname \"$0\")/../",
        "$(dirname \"$0\")/../",
        "\"$(dirname \"$0\")/",
        "$(dirname \"$0\")/",
        "$root/",
        "${root}/",
    ] {
        text = text.replace(prefix, "");
    }
    let mut words: Vec<&str> = text.split_whitespace().collect();
    if words.first() == Some(&"exec") {
        words.remove(0);
    }
    words
        .into_iter()
        .map(|word| {
            let bare = word.trim_matches('"');
            if bare.contains('"') { word } else { bare }
        })
        .filter(|word| !word.starts_with('$') && !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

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
    use panoptes_harness::fixtures;

    #[test]
    fn the_panoptes_repo_scans_to_the_expected_board() {
        let repo = fixtures::repo("panoptes");
        let path = fixtures::fixtures_dir().join("boards/panoptes.json");
        let mut expected: CheckBoard =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        expected.repo = repo.clone();
        assert_eq!(scan_repo(&repo), expected);
    }

    #[test]
    fn an_empty_repo_scans_to_an_empty_board() {
        let board = scan_repo(&fixtures::repo("empty"));
        assert!(board.columns.is_empty());
        assert_eq!(board.summary.total, 0);
    }

    #[test]
    fn commands_are_normalized_the_way_scripts_write_them() {
        assert_eq!(
            normalize_command("  exec sh scripts/check.sh "),
            "sh scripts/check.sh"
        );
        assert_eq!(
            normalize_command(r#"exec sh "$root/scripts/check-commit-msg.sh" "$1""#),
            "sh scripts/check-commit-msg.sh"
        );
        assert_eq!(
            normalize_command(r#"sh "$(dirname "$0")/../scripts/x.sh" "$@""#),
            "sh scripts/x.sh"
        );
        assert_eq!(
            normalize_command("cargo   clippy --workspace -- -D warnings"),
            "cargo clippy --workspace -- -D warnings"
        );
        assert_eq!(
            normalize_command(r#"npx --no -- commitlint --edit "$1""#),
            "npx --no -- commitlint --edit"
        );
    }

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
