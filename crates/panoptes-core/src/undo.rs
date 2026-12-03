//! Single-turn undo: the tree that removes one turn's changes, and the write
//! that puts it on disk. A plan is a three-way merge of trees, so later turns,
//! other sessions and the user's own edits survive; nothing here moves HEAD,
//! the branch, the real index, the stash or the configuration.

use std::path::Path;

use crate::git::trees::{MergeResult, TreeChange, changed_paths, merge_trees};
use crate::lanes::snapshot_tree_tagged;

/// Names the undo engine's private index copies, keeping them apart from a
/// lane's snapshots and from each other in one process.
const SNAPSHOT_TAG: &str = "undo";

/// What reverting one or more turns would do, before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevertPlan {
    /// The worktree tree the plan was made against. Applying only writes a
    /// plan whose worktree still holds this tree.
    pub(crate) current_tree: String,
    /// The tree the plan leaves on disk. It equals `current_tree` when the
    /// merge conflicts, because then nothing is written.
    pub(crate) result_tree: String,
    /// Paths on which a later change and the reverted turn disagree. The
    /// preview names them and nothing is applied.
    pub(crate) conflicts: Vec<String>,
    /// Every path applying the plan writes, with its kind, on the way from
    /// `current_tree` to `result_tree`.
    pub(crate) changes: Vec<TreeChange>,
}

impl RevertPlan {
    /// True when the merge is clean, so applying the plan writes its result
    /// tree. A plan over no turns is clean and changes nothing.
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// Plans the removal of each turn's changes from `worktree`, newest turn
/// first. `turns` are `(before, after)` tree ids in the order the turns ran;
/// a rewind passes several turns and gets one plan.
///
/// The merge base is the turn's own `after` tree, `ours` the worktree as it
/// is now and `theirs` the turn's `before` tree: exactly what the turn did
/// comes out, and everything else stays. Later turns chain through the result
/// in memory, so only the last tree is ever written.
///
/// The newest conflicting turn ends the chain: its paths are named and the
/// plan carries no changes.
pub fn plan_revert(
    repo: &Path,
    worktree: &Path,
    turns: &[(String, String)],
) -> anyhow::Result<RevertPlan> {
    let current_tree = snapshot_tree_tagged(worktree, SNAPSHOT_TAG)?;
    let mut result_tree = current_tree.clone();
    let mut conflicts = Vec::new();
    for (before, after) in turns.iter().rev() {
        match merge_trees(repo, after, &result_tree, before)? {
            MergeResult::Clean { tree } => result_tree = tree,
            MergeResult::Conflicts { files, .. } => {
                conflicts = files;
                result_tree = current_tree.clone();
                break;
            }
        }
    }
    let changes = if conflicts.is_empty() {
        changed_paths(repo, &current_tree, &result_tree)?
    } else {
        Vec::new()
    };
    Ok(RevertPlan {
        current_tree,
        result_tree,
        conflicts,
        changes,
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::git::trees::TreeChangeKind;

    /// A temporary repository whose HEAD never moves: every turn snapshot and
    /// every undo in a test runs against the same commit, so a test can prove
    /// the engine left HEAD, the branch and the real index alone. Nothing in
    /// the fixture depends on the machine's own Git configuration.
    struct Fixture {
        _root: tempfile::TempDir,
        worktree: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().expect("a temp dir");
            let worktree = root.path().join("repo");
            std::fs::create_dir(&worktree).expect("a repo folder");
            let fixture = Self {
                _root: root,
                worktree,
            };
            fixture.git(&["init", "--quiet", "--initial-branch=trunk"]);
            fixture.git(&["config", "commit.gpgsign", "false"]);
            fixture.write("README.md", "start\n");
            fixture.git(&["add", "-A"]);
            fixture.git(&["commit", "--quiet", "-m", "start"]);
            fixture
        }

        fn path(&self) -> &Path {
            &self.worktree
        }

        fn output(&self, args: &[&str]) -> std::process::Output {
            crate::git::command()
                .arg("-C")
                .arg(&self.worktree)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Fixture")
                .env("GIT_AUTHOR_EMAIL", "fixture@localhost")
                .env("GIT_COMMITTER_NAME", "Fixture")
                .env("GIT_COMMITTER_EMAIL", "fixture@localhost")
                .output()
                .expect("git runs")
        }

        fn git(&self, args: &[&str]) -> String {
            let output = self.output(args);
            assert!(
                output.status.success(),
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }

        fn write(&self, path: &str, contents: &str) {
            let target = self.worktree.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("a directory");
            }
            std::fs::write(target, contents).expect("a fixture file");
        }

        fn head(&self) -> String {
            self.git(&["rev-parse", "HEAD"])
        }

        fn index(&self) -> PathBuf {
            crate::git::git_path(&self.worktree, "index").expect("an index path")
        }

        /// The tree of the worktree as it is on disk, made the way the engine
        /// makes it, so a test's turn snapshots are exactly what undo reads.
        fn snapshot(&self) -> String {
            snapshot_tree_tagged(&self.worktree, "test").expect("a snapshot")
        }

        /// One file's contents in a tree, exactly as recorded.
        fn file_in(&self, tree: &str, path: &str) -> String {
            let output = self.output(&["cat-file", "-p", &format!("{tree}:{path}")]);
            assert!(
                output.status.success(),
                "git cat-file failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).expect("a fixture file is text")
        }

        /// A turn's `(before, after)` pair: `edit` runs, then the worktree is
        /// snapshotted again.
        fn turn(&self, edits: &dyn Fn(&Fixture)) -> (String, String) {
            let before = self.snapshot();
            edits(self);
            let after = self.snapshot();
            (before, after)
        }
    }

    #[test]
    fn plan_reverts_a_turn_and_keeps_a_later_one() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        fixture.write("b.txt", "b0\n");
        fixture.write("c.txt", "c0\n");
        let first = fixture.turn(&|f| f.write("a.txt", "a1\n"));
        let second = fixture.turn(&|f| f.write("b.txt", "b1\n"));
        let third = fixture.turn(&|f| f.write("c.txt", "c1\n"));

        let plan = plan_revert(
            fixture.path(),
            fixture.path(),
            std::slice::from_ref(&second),
        )
        .expect("a plan");

        assert_eq!(plan.current_tree, third.1);
        assert!(plan.is_clean(), "{:?}", plan.conflicts);
        assert_eq!(plan.conflicts, Vec::<String>::new());
        assert_eq!(plan.changes.len(), 1, "{:?}", plan.changes);
        assert_eq!(plan.changes[0].path, "b.txt");
        assert_eq!(plan.changes[0].kind, TreeChangeKind::Modified);
        // The reverted turn is gone; the turn before it and the turn after it
        // stay, which is the whole point of merging trees rather than resetting.
        assert_eq!(fixture.file_in(&plan.result_tree, "b.txt"), "b0\n");
        assert_eq!(fixture.file_in(&plan.result_tree, "a.txt"), "a1\n");
        assert_eq!(fixture.file_in(&plan.result_tree, "c.txt"), "c1\n");
        assert_eq!(
            fixture.file_in(&plan.result_tree, "README.md"),
            fixture.file_in(&first.1, "README.md")
        );
    }

    #[test]
    fn plan_keeps_a_later_turn_in_another_hunk_of_the_same_file() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "one\ntwo\nthree\nfour\nfive\n");
        let first = fixture.turn(&|f| f.write("f.txt", "ONE\ntwo\nthree\nfour\nfive\n"));
        let second = fixture.turn(&|f| f.write("f.txt", "ONE\ntwo\nthree\nfour\nFIVE\n"));

        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&first))
            .expect("a plan");

        assert!(plan.is_clean(), "{:?}", plan.conflicts);
        assert_eq!(plan.current_tree, second.1);
        assert_eq!(
            fixture.file_in(&plan.result_tree, "f.txt"),
            "one\ntwo\nthree\nfour\nFIVE\n"
        );
    }

    #[test]
    fn plan_names_the_path_a_later_turn_rewrote_and_changes_nothing() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "one\ntwo\n");
        let first = fixture.turn(&|f| f.write("f.txt", "one from the turn\ntwo\n"));
        // A later turn or the user rewrites the same line.
        fixture.write("f.txt", "one from the user\ntwo\n");
        let before = std::fs::read(fixture.path().join("f.txt")).expect("the file");

        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&first))
            .expect("a plan");

        assert!(!plan.is_clean());
        assert_eq!(plan.conflicts, vec!["f.txt".to_string()]);
        assert_eq!(plan.changes, Vec::new());
        assert_eq!(plan.result_tree, plan.current_tree);
        assert_eq!(
            std::fs::read(fixture.path().join("f.txt")).expect("the file"),
            before,
            "planning a conflicted undo wrote the worktree"
        );
    }

    #[test]
    fn plan_reverts_several_turns_newest_first() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        fixture.write("b.txt", "b0\n");
        let first = fixture.turn(&|f| f.write("a.txt", "a1\n"));
        let second = fixture.turn(&|f| f.write("b.txt", "b1\n"));
        let third = fixture.turn(&|f| f.write("c.txt", "c1\n"));

        let plan = plan_revert(fixture.path(), fixture.path(), &[first, second]).expect("a plan");

        assert!(plan.is_clean(), "{:?}", plan.conflicts);
        assert_eq!(plan.current_tree, third.1);
        assert_eq!(fixture.file_in(&plan.result_tree, "a.txt"), "a0\n");
        assert_eq!(fixture.file_in(&plan.result_tree, "b.txt"), "b0\n");
        // The turn the plan does not cover stays.
        assert_eq!(fixture.file_in(&plan.result_tree, "c.txt"), "c1\n");
    }

    #[test]
    fn plan_keeps_a_user_edit_made_between_turns() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "base\n");
        fixture.write("g.txt", "g base\n");
        let first = fixture.turn(&|f| f.write("f.txt", "turn\n"));
        // Written outside any turn after the turn settled: it is in the
        // current tree and in no turn, so the plan must leave it alone.
        fixture.write("g.txt", "user\n");
        fixture.write("note.txt", "a thought\n");

        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&first))
            .expect("a plan");

        assert!(plan.is_clean(), "{:?}", plan.conflicts);
        assert_eq!(fixture.file_in(&plan.result_tree, "f.txt"), "base\n");
        assert_eq!(fixture.file_in(&plan.result_tree, "g.txt"), "user\n");
        assert_eq!(
            fixture.file_in(&plan.result_tree, "note.txt"),
            "a thought\n"
        );
    }

    #[test]
    fn plan_leaves_head_the_refs_and_the_real_index_alone() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        let turn = fixture.turn(&|f| f.write("a.txt", "a1\n"));
        let head = fixture.head();
        let refs = fixture.git(&["show-ref"]);
        let index = fixture.index();
        let index_before = std::fs::read(&index).expect("the index");
        let modified_before = std::fs::metadata(&index)
            .expect("the index")
            .modified()
            .expect("an index mtime");

        plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn)).expect("a plan");

        assert_eq!(fixture.head(), head);
        assert_eq!(fixture.git(&["show-ref"]), refs);
        assert_eq!(std::fs::read(&index).expect("the index"), index_before);
        assert_eq!(
            std::fs::metadata(&index)
                .expect("the index")
                .modified()
                .expect("an index mtime"),
            modified_before
        );
    }

    #[test]
    fn plan_refuses_a_worktree_holding_an_untracked_nested_repository() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        let turn = fixture.turn(&|f| f.write("a.txt", "a1\n"));
        let nested = fixture.path().join("vendor/nested");
        std::fs::create_dir_all(&nested).expect("a nested folder");
        // A nested repository with a commit of its own, the shape `git add -A`
        // records as a gitlink in the outer repository.
        let init = crate::git::command()
            .args(["init", "--quiet"])
            .arg(&nested)
            .output()
            .expect("git runs");
        assert!(init.status.success());
        std::fs::write(nested.join("inner.txt"), "inner\n").expect("the nested file");
        let commit = crate::git::command()
            .arg("-C")
            .arg(&nested)
            .args(["add", "-A"])
            .output()
            .expect("git runs");
        assert!(commit.status.success());
        let commit = crate::git::command()
            .arg("-C")
            .arg(&nested)
            .args(["commit", "--quiet", "-m", "inner"])
            .env("GIT_AUTHOR_NAME", "Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@localhost")
            .env("GIT_COMMITTER_NAME", "Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@localhost")
            .output()
            .expect("git runs");
        assert!(commit.status.success());

        let error = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
            .expect_err("a nested repository is refused");

        assert!(error.to_string().contains("Nested repository"), "{error}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("a.txt")).expect("the file"),
            "a1\n",
            "a refused plan wrote the worktree"
        );
    }

    #[test]
    fn plan_with_no_turns_is_clean_and_empty() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");

        let plan = plan_revert(fixture.path(), fixture.path(), &[]).expect("a plan");

        assert!(plan.is_clean());
        assert_eq!(plan.result_tree, plan.current_tree);
        assert_eq!(plan.changes, Vec::new());
    }
}
