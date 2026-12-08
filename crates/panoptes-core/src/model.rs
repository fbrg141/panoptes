//! The shared contract every part of Panoptes codes against. Frozen: a
//! change goes through the integrator on `main`, never through a task
//! branch. The rules each type follows are in `docs/swarm-plan.md`.
//!
//! The session types live in `panoptes-harness` so the Pi adapter can
//! implement [`SessionSource`] without depending on this crate; they are
//! re-exported here so every other crate reads one model.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use panoptes_harness::{SessionInfo, SessionSource, SessionState};

/// A folder some Pi session started in, from the folder index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownFolder {
    pub path: PathBuf,
    /// How many sessions ever started in exactly this folder.
    pub session_count: u32,
    /// The newest of those sessions' `updated_at`, Unix milliseconds.
    pub last_active: i64,
    /// Whether the folder is a git repository (`.git` directory or file).
    pub is_git: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ProjectId(pub String);

/// A named set of folders the user's agents work in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub folders: Vec<PathBuf>,
    /// Unix milliseconds.
    pub created_at: i64,
}

/// One directory in a project's folder tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    pub path: PathBuf,
    pub name: String,
    pub is_git: bool,
    pub has_children: bool,
}

/// When a check runs. The order is the order chips are shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Trigger {
    /// A pre-commit or commit-msg hook.
    Commit,
    /// A pre-push hook.
    Push,
    /// A CI workflow on push or pull request.
    Ci,
    /// A CI workflow on a schedule.
    Scheduled,
    /// Nothing runs it: no hook and no CI.
    ByHand,
    /// An agent instructions file tells agents to run it.
    AgentsTold,
}

/// A board column. The order is the column order; empty columns are left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Category {
    Style,
    Types,
    Tests,
    Build,
    Security,
    History,
    Runtime,
}

/// Where a command was seen. `file` is relative to the repository root.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SourceRef {
    pub file: PathBuf,
    /// 1-based line, or `None` for the whole file (a hook script).
    pub line: Option<u32>,
    /// The instruction around the command, for agent instructions.
    pub note: Option<String>,
}

/// One raw sighting of a command, before merging. Scanners emit these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckFinding {
    pub command: String,
    pub trigger: Trigger,
    pub source: SourceRef,
    /// A name the source gives the command (a pre-commit hook's `name`).
    pub label: Option<String>,
}

/// Reads one kind of source in a repository. Scanners only read files.
pub trait CheckScanner {
    fn scan(&self, repo: &Path) -> Vec<CheckFinding>;
}

/// One command a shell script runs, after following calls to other local
/// scripts. `file` is the script the line is in, relative to the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptStep {
    pub command: String,
    pub file: PathBuf,
    pub line: u32,
}

/// Reads a shell script into its steps; owned by task 6, used by task 11.
/// `script` is relative to `repo`. `None` when the file is missing or is not
/// a plain list of commands (see `docs/swarm-plan.md`).
pub trait ScriptReader {
    fn steps(&self, repo: &Path, script: &Path) -> Option<Vec<ScriptStep>>;
}

/// Resolves a package-manager alias (`npm test`, `pnpm lint`, `make lint`)
/// to the command it runs; owned by task 9, used by task 11. `None` when the
/// command is not an alias this repository defines.
pub trait AliasResolver {
    fn resolve(&self, repo: &Path, command: &str) -> Option<String>;
}

/// One card on a board: a command and everywhere it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub command: String,
    pub what: String,
    pub category: Category,
    pub triggers: BTreeSet<Trigger>,
    /// Sorted by file, then line; no duplicates.
    pub sources: Vec<SourceRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BoardSummary {
    pub total: u32,
    /// Checks that run both on push and in CI.
    pub push_and_ci: u32,
    /// Checks only run by hand.
    pub by_hand_only: u32,
}

/// The checks one repository runs on itself, grouped by category.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckBoard {
    pub repo: PathBuf,
    /// In [`Category`] order; empty columns left out.
    pub columns: Vec<(Category, Vec<Check>)>,
    pub summary: BoardSummary,
    /// Every file the board was built from, relative and sorted: a change to
    /// one of their mtimes rebuilds the board.
    pub scanned: Vec<PathBuf>,
}

/// Everything the UI shows, sent whole by the backend on every poll.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Snapshot {
    /// Newest first.
    pub folders: Vec<KnownFolder>,
    pub sessions: Vec<SessionInfo>,
    pub projects: Vec<Project>,
    /// Keyed by repository path.
    pub boards: BTreeMap<PathBuf, CheckBoard>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_harness::fixtures::fixtures_dir;

    #[test]
    fn the_expected_panoptes_board_reads_as_a_board() {
        let text = std::fs::read_to_string(fixtures_dir().join("boards/panoptes.json")).unwrap();
        let board: CheckBoard = serde_json::from_str(&text).unwrap();
        let checks: Vec<&Check> = board.columns.iter().flat_map(|(_, c)| c).collect();
        assert_eq!(board.summary.total as usize, checks.len());
        let categories: Vec<Category> = board.columns.iter().map(|(c, _)| *c).collect();
        let mut sorted = categories.clone();
        sorted.sort();
        assert_eq!(categories, sorted);
        let both = checks
            .iter()
            .filter(|c| c.triggers.contains(&Trigger::Push) && c.triggers.contains(&Trigger::Ci))
            .count();
        assert_eq!(board.summary.push_and_ci as usize, both);
    }

    #[test]
    fn every_expected_finding_file_reads_as_findings() {
        for name in ["panoptes", "node-husky", "python-precommit", "empty"] {
            let path = fixtures_dir().join(format!("findings/{name}.json"));
            let value: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for scanner in ["hooks", "ci", "agents", "manifests"] {
                let findings: Vec<CheckFinding> =
                    serde_json::from_value(value[scanner].clone()).unwrap();
                let mut sorted = findings.clone();
                sorted.sort_by(|a, b| {
                    (&a.source.file, a.source.line, &a.command, a.trigger).cmp(&(
                        &b.source.file,
                        b.source.line,
                        &b.command,
                        b.trigger,
                    ))
                });
                assert_eq!(findings, sorted, "{name} {scanner}");
            }
            for steps in value["scripts"].as_object().unwrap().values() {
                let _: Option<Vec<ScriptStep>> = serde_json::from_value(steps.clone()).unwrap();
            }
        }
    }
}
