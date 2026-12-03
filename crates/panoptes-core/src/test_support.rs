//! Generators for property tests over the file trees turns and checkpoints
//! record. Dev-dependencies are visible only to a crate's own tests, so each
//! test crate keeps the generator families it consumes:
//! `panoptes-app/src/model/test_support.rs` holds the harness-event and
//! session strategies, and this module holds what core consumers (undo,
//! claim checks, tree diffs) need: file trees.

use std::collections::BTreeMap;

use proptest::prelude::*;

/// A relative path inside one worktree: a short name under a source or test
/// directory, occasionally at the root.
pub fn arb_path() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-f]\\.rs",
        "[a-f]\\.rs".prop_map(|name| format!("src/{name}")),
        "[a-f]\\.rs".prop_map(|name| format!("tests/{name}")),
    ]
}

/// A small text file: one to four non-empty lines.
fn arb_file_body() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-z]{1,8}", 1..5).prop_map(|lines| lines.join("\n"))
}

/// A tree of up to `max_files` distinct paths with non-empty bodies. Paths
/// are distinct by construction, the way a real worktree is.
pub fn arb_file_tree(max_files: usize) -> impl Strategy<Value = BTreeMap<String, String>> {
    (1usize..=max_files).prop_flat_map(move |max| {
        prop::collection::hash_set(arb_path(), 1..=max).prop_flat_map(move |paths| {
            let paths: Vec<String> = paths.into_iter().collect();
            prop::collection::vec(arb_file_body(), paths.len())
                .prop_map(move |bodies| paths.iter().cloned().zip(bodies).collect())
        })
    })
}

/// Property tests over temporary git repositories. Every case spawns real git
/// several times, so these are the slow properties the `slow-props` feature is
/// for: a few cases run by default, the full set under the feature.
#[cfg(test)]
mod git_props {
    use std::path::Path;

    use super::*;
    use crate::changes::{self, DiffOptions, FileStatus, TreeRange};

    /// Case count for the git-backed property: few by default, the full
    /// set once `slow-props` is on.
    fn case_config() -> proptest::test_runner::Config {
        proptest::test_runner::Config {
            cases: if cfg!(feature = "slow-props") { 24 } else { 6 },
            ..proptest::test_runner::Config::default()
        }
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        // Panoptes' command scrubbing matters here: without it the ambient
        // GIT_DIR of a git hook or a `git rebase -x check.sh` run would
        // redirect every write into that repository instead of the temp one.
        let output = crate::git::command()
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .expect("git started");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("git output utf-8")
    }

    /// Writes `files` into `repo` and records the tree: paths from
    /// `previous` that are gone are removed first, so `git add -A` picks up
    /// deletions exactly as a worktree edit would.
    fn materialize(
        repo: &Path,
        previous: &BTreeMap<String, String>,
        files: &BTreeMap<String, String>,
    ) -> String {
        for path in previous.keys() {
            let _ = std::fs::remove_file(repo.join(path));
        }
        for (path, body) in files {
            let target = repo.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("directory created");
            }
            std::fs::write(&target, body).expect("file written");
        }
        git(repo, &["add", "-A"]);
        git(repo, &["write-tree"]).trim().to_string()
    }

    proptest! {
        #![proptest_config(case_config())]

        #[test]
        fn tree_diff_lists_only_the_changes_that_were_made(
            before in arb_file_tree(6),
            after in arb_file_tree(6),
        ) {
            let repo = tempfile::tempdir().expect("temporary repository created");
            git(repo.path(), &["init", "--quiet", "--initial-branch=trunk"]);
            git(repo.path(), &["config", "user.name", "Props"]);
            git(repo.path(), &["config", "user.email", "props@example.com"]);
            let from = materialize(repo.path(), &BTreeMap::new(), &before);
            let to = materialize(repo.path(), &before, &after);
            let changes = changes::diff(
                repo.path(),
                &TreeRange { from, to },
                DiffOptions::default(),
            )
            .expect("tree diff computed");

            let mut expected: Vec<(String, FileStatus)> = Vec::new();
            for (path, body) in &before {
                match after.get(path) {
                    None => expected.push((path.clone(), FileStatus::Deleted)),
                    Some(other) => {
                        if other != body {
                            expected.push((path.clone(), FileStatus::Modified));
                        }
                    }
                }
            }
            for path in after.keys() {
                if !before.contains_key(path) {
                    expected.push((path.clone(), FileStatus::Added));
                }
            }
            expected.sort_by(|a, b| a.0.cmp(&b.0));

            let mut listed: Vec<(String, FileStatus)> = changes
                .files
                .iter()
                .map(|file| (file.path.clone(), file.status))
                .collect();
            listed.sort_by(|a, b| a.0.cmp(&b.0));
            prop_assert_eq!(listed, expected.clone());
            prop_assert_eq!(changes.totals.files, expected.len());
            for file in &changes.files {
                match file.status {
                    FileStatus::Added => prop_assert_eq!(
                        file.added as usize,
                        after[&file.path]
                            .split('\n')
                            .count()
                    ),
                    FileStatus::Deleted => prop_assert_eq!(
                        file.removed as usize,
                        before[&file.path]
                            .split('\n')
                            .count()
                    ),
                    _ => {}
                }
            }
        }
    }
}
