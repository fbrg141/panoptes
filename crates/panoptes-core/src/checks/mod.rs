//! The checks a repository already runs on itself, read from its files.
//! Nothing here runs a process.
//!
//! Scanners ([`ci`], [`hooks`], [`manifests`], [`agents`]) emit raw
//! findings; [`board`] expands script calls through [`scripts`], merges the
//! findings and names them from [`known_tools`].

pub mod agents;
pub mod board;
pub mod ci;
pub mod hooks;
pub mod known_tools;
pub mod manifests;
pub mod scripts;

use std::path::Path;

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

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_fixtures as fixtures;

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
}
