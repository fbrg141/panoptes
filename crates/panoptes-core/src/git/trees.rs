//! Tree-level Git helpers: a commit identity for a bare tree, a three-way
//! merge in memory, and the paths that differ between two trees. Every command
//! here writes objects only; none moves a ref, HEAD, the index, the worktree,
//! the stash or the configuration.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, bail};

/// Panoptes reads and writes trees outside the user's own history, so the
/// commits it needs carry Panoptes' identity: the user's name, email and
/// signing setup must not appear in them, and they must not be required.
const IDENTITY_NAME: &str = "Panoptes";
const IDENTITY_EMAIL: &str = "panoptes@localhost";

/// The message a synthetic commit carries. Such a commit is a merge identity
/// for a tree, not a record of work: nothing references it, and it keeps the
/// message review previews have always written.
const COMMIT_MESSAGE: &str = "Panoptes review snapshot";

/// A `git` command in `repo`. The commands in this module take object ids and
/// never a path, so no path is read as a pathspec.
fn git(repo: &Path) -> Command {
    let mut command = crate::git::command();
    command.arg("-C").arg(repo);
    command
}

/// Writes a commit for `tree` and returns its id, without creating a ref.
/// Merge commands want history rather than a bare tree, and a reviewed or
/// restored tree brings none of its own; this gives it one Panoptes owns.
pub(crate) fn synthetic_commit(
    repo: &Path,
    tree: &str,
    parents: &[&str],
) -> anyhow::Result<String> {
    let mut command = git(repo);
    command.args(["-c", "commit.gpgsign=false", "commit-tree", tree]);
    for parent in parents {
        command.arg("-p").arg(parent);
    }
    command
        .args(["-m", COMMIT_MESSAGE])
        .env("GIT_AUTHOR_NAME", IDENTITY_NAME)
        .env("GIT_AUTHOR_EMAIL", IDENTITY_EMAIL)
        .env("GIT_COMMITTER_NAME", IDENTITY_NAME)
        .env("GIT_COMMITTER_EMAIL", IDENTITY_EMAIL);
    crate::git::checked_stdout(
        "git commit-tree",
        crate::git::output(&mut command, None).context("Could not run git commit-tree")?,
    )
}

/// What a three-way merge produced. `tree` is the result in both arms, so a
/// caller can read or diff it either way; a conflict tree holds the conflict
/// markers Git wrote, exactly as a real merge would leave them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MergeResult {
    Clean { tree: String },
    Conflicts { tree: String, files: Vec<String> },
}

/// Merges `ours_tree` and `theirs_tree` over `base_tree` in memory and returns
/// the merged tree, naming the conflicted paths when there are any. Nothing is
/// applied: the result is a tree object, never a worktree, index or ref.
///
/// Each tree is committed first: `merge-tree` merges history, and a bare tree
/// names none.
pub(crate) fn merge_trees(
    repo: &Path,
    base_tree: &str,
    ours_tree: &str,
    theirs_tree: &str,
) -> anyhow::Result<MergeResult> {
    let base = synthetic_commit(repo, base_tree, &[])?;
    let ours = synthetic_commit(repo, ours_tree, &[&base])?;
    let theirs = synthetic_commit(repo, theirs_tree, &[&base])?;
    let mut command = git(repo);
    command.args([
        "merge-tree",
        "--write-tree",
        "--name-only",
        "-z",
        &format!("--merge-base={base}"),
        &ours,
        &theirs,
    ]);
    let output = crate::git::output(&mut command, None).context("Could not run git merge-tree")?;
    // Exit 0 is a clean merge and exit 1 a conflicted one; anything else is a
    // failure, which is never presented as either.
    match output.status.code() {
        Some(code @ (0 | 1)) => {
            let (tree, files) = parse_merge_output(&String::from_utf8_lossy(&output.stdout))?;
            if code == 0 {
                return Ok(MergeResult::Clean { tree });
            }
            if files.is_empty() {
                bail!("git merge-tree reported a conflict without naming its files");
            }
            Ok(MergeResult::Conflicts { tree, files })
        }
        _ => bail!(
            "git merge-tree failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

/// With `-z`, the first record is the result tree, conflict paths follow it
/// until an empty record introduces the optional diagnostic messages.
fn parse_merge_output(output: &str) -> anyhow::Result<(String, Vec<String>)> {
    let mut records = output.split('\0');
    let tree = records.next().unwrap_or_default().to_string();
    if tree.is_empty() {
        bail!("git merge-tree reported no result tree");
    }
    let files = records
        .take_while(|record| !record.is_empty())
        .map(ToString::to_string)
        .collect();
    Ok((tree, files))
}

/// How one path differs between two trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeChangeKind {
    Added,
    Modified,
    Deleted,
    TypeChanged,
}

/// One path that differs between two trees. Renames are not detected, so a
/// moved file is one deleted path and one added path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TreeChange {
    pub(crate) path: String,
    pub(crate) kind: TreeChangeKind,
}

/// The paths that differ between two trees, with their kind. Rename detection
/// is off, whatever the user's `diff.renames` setting says, so the same pair of
/// trees always gives the same list.
pub(crate) fn changed_paths(
    repo: &Path,
    from_tree: &str,
    to_tree: &str,
) -> anyhow::Result<Vec<TreeChange>> {
    let mut command = git(repo);
    command.args([
        "diff-tree",
        "-r",
        "-z",
        "--name-status",
        "--no-commit-id",
        "--no-renames",
        "--end-of-options",
        from_tree,
        to_tree,
    ]);
    let output = crate::git::output(&mut command, None).context("Could not run git diff-tree")?;
    if !output.status.success() {
        bail!(
            "git diff-tree failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    parse_name_status(&String::from_utf8_lossy(&output.stdout))
}

/// `-z --name-status` writes a status record and a path record per change.
/// Without rename detection a tree diff reports added, modified, deleted and
/// type-changed paths only; anything else is a reading Panoptes cannot vouch
/// for.
fn parse_name_status(output: &str) -> anyhow::Result<Vec<TreeChange>> {
    let mut records = output.split('\0').filter(|record| !record.is_empty());
    let mut changes = Vec::new();
    while let Some(status) = records.next() {
        let kind = match status {
            "A" => TreeChangeKind::Added,
            "M" => TreeChangeKind::Modified,
            "D" => TreeChangeKind::Deleted,
            "T" => TreeChangeKind::TypeChanged,
            other => bail!("Unsupported git diff status {other}"),
        };
        let path = records.next().context("Missing diff path")?.to_string();
        changes.push(TreeChange { path, kind });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// A temporary repository with no user identity in its configuration. The
    /// fixture names itself through the environment, so a test that passes
    /// here does not depend on the machine's Git setup.
    struct Fixture {
        _root: tempfile::TempDir,
        repo: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().expect("a temp dir");
            let repo = root.path().join("repo");
            std::fs::create_dir(&repo).expect("a repo folder");
            let fixture = Self { _root: root, repo };
            fixture.git(&["init", "--quiet", "--initial-branch=trunk"]);
            fixture
        }

        fn path(&self) -> &Path {
            &self.repo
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

        fn output(&self, args: &[&str]) -> std::process::Output {
            crate::git::command()
                .arg("-C")
                .arg(&self.repo)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Fixture")
                .env("GIT_AUTHOR_EMAIL", "fixture@localhost")
                .env("GIT_COMMITTER_NAME", "Fixture")
                .env("GIT_COMMITTER_EMAIL", "fixture@localhost")
                .output()
                .expect("git runs")
        }

        fn write(&self, path: &str, contents: &str) {
            std::fs::write(self.repo.join(path), contents).expect("write a fixture file");
        }

        fn write_bytes(&self, path: &str, contents: &[u8]) {
            std::fs::write(self.repo.join(path), contents).expect("write a fixture file");
        }

        fn remove(&self, path: &str) {
            std::fs::remove_file(self.repo.join(path)).expect("remove a fixture file");
        }

        /// Commits everything and returns the new commit id.
        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "--quiet", "-m", message]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn branch(&self, name: &str) {
            self.git(&["checkout", "--quiet", "-b", name]);
        }

        fn checkout(&self, name: &str) {
            self.git(&["checkout", "--quiet", name]);
        }

        fn tree(&self, reference: &str) -> String {
            self.git(&["rev-parse", &format!("{reference}^{{tree}}")])
        }

        /// The contents of one file in a tree.
        fn file(&self, tree: &str, path: &str) -> String {
            self.git(&["cat-file", "-p", &format!("{tree}:{path}")])
        }
    }

    #[test]
    fn edits_to_different_files_merge_cleanly() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        fixture.write("b.txt", "b\n");
        fixture.commit("base");
        let base = fixture.tree("trunk");

        fixture.branch("ours");
        fixture.write("a.txt", "a ours\n");
        fixture.commit("ours");
        let ours = fixture.tree("ours");

        fixture.checkout("trunk");
        fixture.branch("theirs");
        fixture.write("b.txt", "b theirs\n");
        fixture.commit("theirs");
        let theirs = fixture.tree("theirs");

        let refs = fixture.git(&["show-ref"]);
        let merged = merge_trees(fixture.path(), &base, &ours, &theirs).expect("a merge");
        let MergeResult::Clean { tree } = merged else {
            panic!("expected a clean merge, got {merged:?}");
        };
        assert_eq!(fixture.file(&tree, "a.txt"), "a ours");
        assert_eq!(fixture.file(&tree, "b.txt"), "b theirs");
        assert_eq!(fixture.git(&["show-ref"]), refs);
    }

    #[test]
    fn different_hunks_in_one_file_merge_cleanly() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "one\ntwo\nthree\nfour\nfive\nsix\n");
        fixture.commit("base");
        let base = fixture.tree("trunk");

        fixture.branch("ours");
        fixture.write("f.txt", "ONE\ntwo\nthree\nfour\nfive\nsix\n");
        fixture.commit("ours");
        let ours = fixture.tree("ours");

        fixture.checkout("trunk");
        fixture.branch("theirs");
        fixture.write("f.txt", "one\ntwo\nthree\nfour\nfive\nSIX\n");
        fixture.commit("theirs");
        let theirs = fixture.tree("theirs");

        let merged = merge_trees(fixture.path(), &base, &ours, &theirs).expect("a merge");
        let MergeResult::Clean { tree } = merged else {
            panic!("expected a clean merge, got {merged:?}");
        };
        assert_eq!(
            fixture.file(&tree, "f.txt"),
            "ONE\ntwo\nthree\nfour\nfive\nSIX"
        );
    }

    #[test]
    fn a_conflict_on_the_same_lines_names_the_file_and_keeps_its_tree() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "one\ntwo\n");
        fixture.commit("base");
        let base = fixture.tree("trunk");

        fixture.branch("ours");
        fixture.write("f.txt", "ours\ntwo\n");
        fixture.commit("ours");
        let ours = fixture.tree("ours");

        fixture.checkout("trunk");
        fixture.branch("theirs");
        fixture.write("f.txt", "theirs\ntwo\n");
        fixture.commit("theirs");
        let theirs = fixture.tree("theirs");

        let merged = merge_trees(fixture.path(), &base, &ours, &theirs).expect("a merge");
        let MergeResult::Conflicts { tree, files } = merged else {
            panic!("expected a conflict, got {merged:?}");
        };
        assert_eq!(files, vec!["f.txt".to_string()]);
        assert_eq!(fixture.git(&["cat-file", "-t", &tree]), "tree");
        let conflicted = fixture.file(&tree, "f.txt");
        assert!(conflicted.starts_with("<<<<<<< "), "{conflicted}");
        assert!(conflicted.contains("\nours\n"), "{conflicted}");
        assert!(conflicted.contains("\ntheirs\n"), "{conflicted}");
    }

    #[test]
    fn a_binary_conflict_names_the_file() {
        let fixture = Fixture::new();
        fixture.write_bytes("image.bin", &[0, 1, 2, 3]);
        fixture.commit("base");
        let base = fixture.tree("trunk");

        fixture.branch("ours");
        fixture.write_bytes("image.bin", &[0, 9, 2, 3]);
        fixture.commit("ours");
        let ours = fixture.tree("ours");

        fixture.checkout("trunk");
        fixture.branch("theirs");
        fixture.write_bytes("image.bin", &[0, 7, 2, 3]);
        fixture.commit("theirs");
        let theirs = fixture.tree("theirs");

        let merged = merge_trees(fixture.path(), &base, &ours, &theirs).expect("a merge");
        let MergeResult::Conflicts { files, .. } = merged else {
            panic!("expected a conflict, got {merged:?}");
        };
        assert_eq!(files, vec!["image.bin".to_string()]);
    }

    #[test]
    fn a_deleted_versus_modified_file_is_named() {
        let fixture = Fixture::new();
        fixture.write("gone.txt", "kept\n");
        fixture.commit("base");
        let base = fixture.tree("trunk");

        fixture.branch("ours");
        fixture.remove("gone.txt");
        fixture.commit("ours deletes it");
        let ours = fixture.tree("ours");

        fixture.checkout("trunk");
        fixture.branch("theirs");
        fixture.write("gone.txt", "kept\nchanged\n");
        fixture.commit("theirs edits it");
        let theirs = fixture.tree("theirs");

        let merged = merge_trees(fixture.path(), &base, &ours, &theirs).expect("a merge");
        let MergeResult::Conflicts { files, .. } = merged else {
            panic!("expected a conflict, got {merged:?}");
        };
        assert_eq!(files, vec!["gone.txt".to_string()]);
    }

    #[test]
    fn a_synthetic_commit_needs_no_user_identity_and_writes_no_ref() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a\n");
        let parent = fixture.commit("base");
        // The repository carries no identity of its own: the fixture named its
        // own commits through the environment, as a merge identity must not
        // depend on what the machine's Git configuration holds.
        assert!(
            !fixture
                .output(&["config", "--local", "user.name"])
                .status
                .success()
        );
        assert!(
            !fixture
                .output(&["config", "--local", "user.email"])
                .status
                .success()
        );

        let tree = fixture.tree("trunk");
        // A second parent, so the parents slice is read as a list.
        fixture.branch("second");
        fixture.write("b.txt", "b\n");
        let other = fixture.commit("second");
        let head = fixture.git(&["rev-parse", "HEAD"]);
        let refs = fixture.git(&["show-ref"]);
        let commit = synthetic_commit(fixture.path(), &tree, &[&parent, &other])
            .expect("a synthetic commit");

        assert_eq!(
            fixture.git(&["rev-parse", &format!("{commit}^{{tree}}")]),
            tree
        );
        assert_eq!(fixture.git(&["rev-parse", &format!("{commit}^1")]), parent);
        assert_eq!(fixture.git(&["rev-parse", &format!("{commit}^2")]), other);
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(fixture.git(&["show-ref"]), refs);
        let body = fixture.git(&["cat-file", "-p", &commit]);
        assert!(
            body.contains("author Panoptes <panoptes@localhost>"),
            "{body}"
        );
        assert!(
            body.contains("committer Panoptes <panoptes@localhost>"),
            "{body}"
        );
        assert!(!body.contains("gpgsig"), "{body}");
        assert_eq!(
            fixture.git(&["rev-parse", &format!("{commit}:a.txt")]),
            fixture.git(&["rev-parse", &format!("{tree}:a.txt")])
        );
    }

    #[test]
    fn changed_paths_names_each_change_and_reports_a_rename_as_add_and_delete() {
        let fixture = Fixture::new();
        fixture.write("modify.txt", "one\n");
        fixture.write("delete.txt", "gone\n");
        fixture.write("rename.txt", "rename me\n");
        fixture.write("type.txt", "text\n");
        fixture.commit("base");
        let from = fixture.tree("trunk");
        // A user's rename detection must not change what a change list means.
        fixture.git(&["config", "diff.renames", "true"]);
        fixture.write("modify.txt", "one\ntwo\n");
        fixture.write("added.txt", "new\n");
        fixture.remove("delete.txt");
        fixture.git(&["mv", "rename.txt", "renamed.txt"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            fixture.remove("type.txt");
            symlink("modify.txt", fixture.path().join("type.txt")).expect("a symlink");
        }
        fixture.commit("changed");
        let to = fixture.tree("trunk");

        let mut changes = changed_paths(fixture.path(), &from, &to)
            .expect("a change list")
            .into_iter()
            .map(|change| (change.path, change.kind))
            .collect::<Vec<_>>();
        changes.sort_by(|left, right| left.0.cmp(&right.0));
        let mut expected = vec![
            ("added.txt".to_string(), TreeChangeKind::Added),
            ("delete.txt".to_string(), TreeChangeKind::Deleted),
            ("modify.txt".to_string(), TreeChangeKind::Modified),
            ("rename.txt".to_string(), TreeChangeKind::Deleted),
            ("renamed.txt".to_string(), TreeChangeKind::Added),
        ];
        #[cfg(unix)]
        expected.push(("type.txt".to_string(), TreeChangeKind::TypeChanged));
        expected.sort_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(changes, expected);
        assert!(
            changed_paths(fixture.path(), &to, &to)
                .expect("a change list")
                .is_empty()
        );
    }
}
