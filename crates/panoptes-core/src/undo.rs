//! Single-turn undo: the tree that removes one turn's changes, and the write
//! that puts it on disk. A plan is a three-way merge of trees, so later turns,
//! other sessions and the user's own edits survive; nothing here moves HEAD,
//! the branch, the real index, the stash or the configuration.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use crate::git::trees::{MergeResult, TreeChange, TreeChangeKind, changed_paths, merge_trees};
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

/// The outcome of [`apply_plan`]. A worktree that moved on since the plan was
/// made is a value, not an error: the caller plans again instead of treating
/// its own race as a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// The plan was written; the worktree now holds this tree.
    Wrote { tree: String },
    /// The worktree no longer holds the plan's current tree, so nothing was
    /// written.
    Stale { current_tree: String },
}

/// Writes `plan` to `worktree` and leaves `plan.result_tree` on disk: blob
/// content with its mode, symlinks as symlinks, deletions, new folders, and
/// the folders a deletion leaves empty removed.
///
/// Every check runs before the first write. A plan that conflicts, whose
/// worktree moved on, whose paths leave the worktree or cross a symlinked
/// folder, that would write a path the worktree ignores, that would change a
/// nested repository, or that would remove anything the plan's trees do not
/// account for (an ignored file, a folder of the user's own, or a folder that
/// holds nothing) is refused with nothing written. HEAD, the branch, the real
/// index, the stash and the configuration are never touched.
pub fn apply_plan(worktree: &Path, plan: &RevertPlan) -> anyhow::Result<Applied> {
    if !plan.is_clean() {
        bail!(
            "Refusing a conflicted undo plan; it names {}",
            plan.conflicts.join(", ")
        );
    }
    let current_tree = snapshot_tree_tagged(worktree, SNAPSHOT_TAG)?;
    if current_tree != plan.current_tree {
        return Ok(Applied::Stale { current_tree });
    }
    let current = tree_entries(worktree, &plan.current_tree)?;
    let result = tree_entries(worktree, &plan.result_tree)?;
    let writes = planned_writes(worktree, plan, &current, &result)?;
    write_plan(worktree, &writes)?;
    let written = snapshot_tree_tagged(worktree, SNAPSHOT_TAG)?;
    if written != plan.result_tree {
        bail!(
            "The undo left tree {written} on disk instead of the planned {}",
            plan.result_tree
        );
    }
    Ok(Applied::Wrote { tree: written })
}

/// The mode Git records for one tree entry. Only the modes Panoptes' trees
/// hold are applied; another one would be written without knowing what it
/// means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Regular,
    Executable,
    Symlink,
    NestedRepository,
}

impl Mode {
    fn parse(mode: &str) -> anyhow::Result<Self> {
        match mode {
            "100644" => Ok(Mode::Regular),
            "100755" => Ok(Mode::Executable),
            "120000" => Ok(Mode::Symlink),
            "160000" => Ok(Mode::NestedRepository),
            other => bail!("Unsupported git tree mode {other}"),
        }
    }

    fn executable(self) -> bool {
        matches!(self, Mode::Executable)
    }
}

/// One entry of a tree: how it is meant to appear and the object that holds
/// its content.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    mode: Mode,
    object: String,
}

/// Every entry of a tree, by path.
fn tree_entries(worktree: &Path, tree: &str) -> anyhow::Result<BTreeMap<String, Entry>> {
    let output = crate::git::git(
        worktree,
        &[
            "ls-tree",
            "-r",
            "-z",
            "--full-tree",
            "--end-of-options",
            tree,
        ],
    )?;
    if !output.status.success() {
        return Err(crate::git::command_failed("git ls-tree", &output));
    }
    parse_tree_entries(&output.stdout)
}

/// `ls-tree -z` writes `<mode> SP <type> SP <object> TAB <path> NUL` per entry.
fn parse_tree_entries(output: &[u8]) -> anyhow::Result<BTreeMap<String, Entry>> {
    let text = String::from_utf8_lossy(output);
    let mut entries = BTreeMap::new();
    for record in text.split('\0').filter(|record| !record.is_empty()) {
        let (meta, path) = record
            .split_once('\t')
            .with_context(|| format!("Malformed tree entry {record:?}"))?;
        let mut fields = meta.split(' ');
        let mode = fields.next().context("Missing tree entry mode")?;
        let kind = fields.next().context("Missing tree entry type")?;
        let object = fields.next().context("Missing tree entry object")?;
        // A tree entry is a blob, or a commit for the gitlink of a nested
        // repository; anything else is a shape Panoptes does not write.
        if !matches!(kind, "blob" | "commit") {
            bail!("Unsupported tree entry type {kind} at {path}");
        }
        entries.insert(
            path.to_string(),
            Entry {
                mode: Mode::parse(mode)?,
                object: object.to_string(),
            },
        );
    }
    Ok(entries)
}

/// The writes a checked plan carries.
#[derive(Debug)]
struct Writes {
    removals: Vec<String>,
    files: Vec<FileWrite>,
}

/// One file or symlink the plan writes, with its content read out of the
/// result tree.
#[derive(Debug)]
struct FileWrite {
    path: String,
    entry: Entry,
    contents: Vec<u8>,
}

/// Reads and checks everything the plan writes, so a refusal happens before
/// any path is touched.
fn planned_writes(
    worktree: &Path,
    plan: &RevertPlan,
    current: &BTreeMap<String, Entry>,
    result: &BTreeMap<String, Entry>,
) -> anyhow::Result<Writes> {
    let removals: Vec<String> = plan
        .changes
        .iter()
        .filter(|change| {
            matches!(
                change.kind,
                TreeChangeKind::Deleted | TreeChangeKind::TypeChanged
            )
        })
        .map(|change| change.path.clone())
        .collect();
    let removal_set: HashSet<&str> = removals.iter().map(String::as_str).collect();
    // Where each entry lands, checked before anything is read or written: a
    // plan built outside this module still cannot write outside the worktree.
    let targets = plan
        .changes
        .iter()
        .map(|change| checked_target(worktree, &change.path, &removal_set))
        .collect::<anyhow::Result<Vec<PathBuf>>>()?;
    // The plan is exactly its trees' difference, so applying it writes every
    // path the trees describe and no other.
    if changed_paths(worktree, &plan.current_tree, &plan.result_tree)? != plan.changes {
        bail!("The undo plan does not match the difference between its trees");
    }
    let mut files = Vec::new();
    for (change, target) in plan.changes.iter().zip(targets) {
        let previous = current.get(&change.path);
        if matches!(
            previous.map(|entry| entry.mode),
            Some(Mode::NestedRepository)
        ) {
            bail!(
                "Refusing to undo {}: a nested repository holds contents the turn's trees do not",
                change.path
            );
        }
        if change.kind == TreeChangeKind::Deleted {
            continue;
        }
        let entry = result.get(&change.path).cloned().with_context(|| {
            format!(
                "The undo plan writes {} but its result tree does not hold it",
                change.path
            )
        })?;
        if entry.mode == Mode::NestedRepository {
            bail!(
                "Refusing to undo {}: restoring a nested repository needs its own repository",
                change.path
            );
        }
        // A symlink is never written through: it would land the content
        // wherever the link points, which may be outside the worktree.
        if matches!(previous.map(|entry| entry.mode), Some(Mode::Symlink))
            && entry.mode != Mode::Symlink
            && !removal_set.contains(change.path.as_str())
        {
            bail!(
                "Refusing to write {}: it is a symlink the plan does not remove",
                change.path
            );
        }
        // Writing a file where a folder stands removes the folder, so nothing
        // may be inside it that the plan does not delete.
        if std::fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.is_dir()) {
            let mut leaves = Vec::new();
            let mut empty_folders = Vec::new();
            collect_leaves(&target, &change.path, &mut leaves, &mut empty_folders)?;
            for leaf in leaves {
                if !removal_set.contains(leaf.as_str()) {
                    bail!(
                        "Refusing to undo {}: it would remove {leaf}, which the turn's trees never recorded",
                        change.path
                    );
                }
            }
            // Git records no empty folder, so a folder holding only folders is
            // the user's own. The removals cannot empty it, and writing over it
            // would fail halfway through the plan.
            if let Some(folder) = empty_folders.first() {
                bail!(
                    "Refusing to undo {}: it would remove the folder {folder}, which holds nothing the turn's trees recorded",
                    change.path
                );
            }
        }
        files.push(FileWrite {
            path: change.path.clone(),
            entry: entry.clone(),
            contents: blob(worktree, &entry.object)?,
        });
    }
    let written: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let ignored = ignored_paths(worktree, &written)?;
    if !ignored.is_empty() {
        bail!(
            "Refusing to write {}: the worktree's ignore rules cover them, so a snapshot could not record the undo",
            ignored.join(", ")
        );
    }
    Ok(Writes { removals, files })
}

/// The path a plan entry names, checked to stay inside `worktree`. Tree paths
/// are relative by construction; this keeps the writing half honest for a plan
/// built anywhere, refuses the repository's own folder, and refuses to write
/// through a symlinked folder, which would land the path outside unless the
/// plan removes that symlink first.
fn checked_target(
    worktree: &Path,
    path: &str,
    removals: &HashSet<&str>,
) -> anyhow::Result<PathBuf> {
    if path.is_empty() || path.starts_with('/') {
        bail!("Refusing the undo path {path:?}: it is not relative to the worktree");
    }
    let mut target = worktree.to_path_buf();
    let mut prefix = String::new();
    let components: Vec<&str> = path.split('/').collect();
    for (index, component) in components.iter().enumerate() {
        if component.is_empty() || *component == "." || *component == ".." {
            bail!("Refusing the undo path {path:?}: it does not stay inside the worktree");
        }
        if component.eq_ignore_ascii_case(".git") {
            bail!("Refusing the undo path {path:?}: it names the repository's own folder");
        }
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(component);
        target = target.join(component);
        let last = index + 1 == components.len();
        if last || removals.contains(prefix.as_str()) {
            continue;
        }
        if std::fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.is_symlink()) {
            bail!(
                "Refusing the undo path {path:?}: {prefix} is a symlink, so the write could leave the worktree"
            );
        }
    }
    Ok(target)
}

/// Every file and symlink under `dir`, named the way the trees name it, and
/// every folder under it that holds no file at all. Reports whether it found
/// any file, so a caller can tell a folder that the plan's removals empty from
/// one that was already empty.
fn collect_leaves(
    dir: &Path,
    prefix: &str,
    leaves: &mut Vec<String>,
    empty_folders: &mut Vec<String>,
) -> anyhow::Result<bool> {
    let entries = std::fs::read_dir(dir).with_context(|| format!("Could not read {prefix}"))?;
    let mut holds_a_file = false;
    for entry in entries {
        let entry = entry.with_context(|| format!("Could not read {prefix}"))?;
        let name = entry.file_name();
        let path = format!("{prefix}/{}", name.to_string_lossy());
        if entry.file_type()?.is_dir() {
            if collect_leaves(&entry.path(), &path, leaves, empty_folders)? {
                holds_a_file = true;
            } else {
                empty_folders.push(path);
            }
        } else {
            leaves.push(path);
            holds_a_file = true;
        }
    }
    Ok(holds_a_file)
}

/// The content of a blob, exactly as the tree recorded it.
fn blob(worktree: &Path, object: &str) -> anyhow::Result<Vec<u8>> {
    let output = crate::git::git(worktree, &["cat-file", "blob", object])?;
    if !output.status.success() {
        return Err(crate::git::command_failed("git cat-file", &output));
    }
    Ok(output.stdout)
}

/// The paths among `paths` that the worktree's ignore rules cover. A path Git
/// already tracks is not among them: writing it is what an undo of a tracked
/// change does.
fn ignored_paths(worktree: &Path, paths: &[String]) -> anyhow::Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let input = format!("{}\0", paths.join("\0"));
    let mut command = crate::git::command();
    command
        .arg("-C")
        .arg(worktree)
        .args(["check-ignore", "-z", "--stdin"]);
    let output = crate::git::output(&mut command, Some(input.as_bytes()))?;
    // Exit 1 means none of them is ignored, and is not a failure.
    match output.status.code() {
        Some(0) => {}
        Some(1) => return Ok(Vec::new()),
        _ => return Err(crate::git::command_failed("git check-ignore", &output)),
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|record| !record.is_empty())
        .map(ToString::to_string)
        .collect())
}

/// Writes the checked plan: removals first, then the folders they emptied, so
/// a file replacing a folder finds it empty.
fn write_plan(worktree: &Path, writes: &Writes) -> anyhow::Result<()> {
    for path in &writes.removals {
        remove_entry(worktree, path)?;
    }
    for path in &writes.removals {
        prune_empty_folders(worktree, path)?;
    }
    for file in &writes.files {
        write_file(worktree, file)?;
    }
    Ok(())
}

/// Removes one planned deletion. A folder is left for the write that replaces
/// it, which needs it empty and then removes it.
fn remove_entry(worktree: &Path, path: &str) -> anyhow::Result<()> {
    let target = worktree.join(path);
    match std::fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => std::fs::remove_file(&target).with_context(|| format!("Could not remove {path}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("Could not read {path}")),
    }
}

/// Removes the folders a deletion left empty, up to the worktree. A folder
/// holding anything else stays, and the walk stops there.
fn prune_empty_folders(worktree: &Path, path: &str) -> anyhow::Result<()> {
    let mut prefix = path;
    while let Some((parent, _)) = prefix.rsplit_once('/') {
        match std::fs::remove_dir(worktree.join(parent)) {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                ) =>
            {
                return Ok(());
            }
            Err(error) => {
                return Err(error).with_context(|| format!("Could not remove the folder {parent}"));
            }
        }
        prefix = parent;
    }
    Ok(())
}

/// Writes one file or symlink, replacing whatever the plan removed or a mode
/// change left in place.
fn write_file(worktree: &Path, file: &FileWrite) -> anyhow::Result<()> {
    let target = worktree.join(&file.path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Could not create the folder for {}", file.path))?;
    }
    clear_target(&target, &file.path)?;
    match file.entry.mode {
        Mode::Symlink => write_symlink(&target, &file.contents, &file.path),
        Mode::Regular | Mode::Executable => {
            std::fs::write(&target, &file.contents)
                .with_context(|| format!("Could not write {}", file.path))?;
            set_executable(&target, file.entry.mode.executable())
                .with_context(|| format!("Could not set the mode of {}", file.path))
        }
        Mode::NestedRepository => bail!(
            "Refusing to write {}: restoring a nested repository needs its own repository",
            file.path
        ),
    }
}

/// Removes whatever sits where the plan writes. A folder can only be one the
/// plan deletes down to empty, which [`planned_writes`] checked.
fn clear_target(target: &Path, path: &str) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(target) {
        Ok(metadata) if metadata.is_dir() => std::fs::remove_dir(target)
            .with_context(|| format!("Could not remove the empty folder {path}")),
        Ok(_) => std::fs::remove_file(target).with_context(|| format!("Could not remove {path}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("Could not read {path}")),
    }
}

#[cfg(unix)]
fn write_symlink(target: &Path, contents: &[u8], path: &str) -> anyhow::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let link = std::ffi::OsStr::from_bytes(contents);
    std::os::unix::fs::symlink(link, target).with_context(|| format!("Could not link {path}"))
}

#[cfg(not(unix))]
fn write_symlink(_target: &Path, _contents: &[u8], path: &str) -> anyhow::Result<()> {
    bail!("Cannot write the symlink {path}: this platform has none")
}

/// Sets the executable bit a tree records, keeping the other permission bits
/// the user's file already has so an undo does not widen its access.
#[cfg(unix)]
fn set_executable(target: &Path, executable: bool) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let current = std::fs::metadata(target)?.permissions().mode() & 0o7777;
    let wanted = if executable {
        current | 0o111
    } else {
        current & !0o111
    };
    if wanted != current {
        std::fs::set_permissions(target, std::fs::Permissions::from_mode(wanted))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_executable(_target: &Path, _executable: bool) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::path::{Path, PathBuf};

    use proptest::prelude::*;

    use super::*;
    use crate::git::trees::TreeChangeKind;

    /// One entry of the worktree as a test found it.
    #[derive(Debug, PartialEq, Eq)]
    enum Disk {
        File(Vec<u8>),
        Symlink(String),
    }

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
            fixture.git(&["commit", "--quiet", "--allow-empty", "-m", "start"]);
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

        fn remove(&self, path: &str) {
            std::fs::remove_file(self.worktree.join(path)).expect("a removed fixture file");
        }

        /// Commits everything on disk, the way a lane turn starts from a
        /// committed tree, and returns the new HEAD.
        fn commit(&self, message: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "--quiet", "-m", message]);
            self.head()
        }

        /// `git status --porcelain`, with the leading space of a line kept:
        /// it is part of the change Git reports.
        fn status(&self) -> String {
            let output = self.output(&["status", "--porcelain"]);
            assert!(
                output.status.success(),
                "git status failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_string()
        }

        fn root(&self) -> &Path {
            self.worktree.parent().expect("a sandbox root")
        }

        #[cfg(unix)]
        fn symlink(&self, path: &str, target: &str) {
            let link = self.worktree.join(path);
            if let Some(parent) = link.parent() {
                std::fs::create_dir_all(parent).expect("a directory");
            }
            std::os::unix::fs::symlink(target, &link).expect("a symlink");
        }

        #[cfg(unix)]
        fn exec(&self, path: &str) {
            use std::os::unix::fs::PermissionsExt;
            let target = self.worktree.join(path);
            let mode = std::fs::metadata(&target)
                .expect("a file")
                .permissions()
                .mode();
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode | 0o111))
                .expect("the executable bit");
        }

        #[cfg(unix)]
        fn mode(&self, path: &str) -> u32 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(self.worktree.join(path))
                .expect("a file")
                .permissions()
                .mode()
                & 0o777
        }

        fn read_link(&self, path: &str) -> String {
            std::fs::read_link(self.worktree.join(path))
                .expect("a symlink")
                .to_string_lossy()
                .into_owned()
        }

        fn is_symlink(&self, path: &str) -> bool {
            std::fs::symlink_metadata(self.worktree.join(path))
                .expect("an entry")
                .file_type()
                .is_symlink()
        }

        /// Everything the worktree holds outside its `.git` folder, by path.
        /// Two of these are equal exactly when writing changed nothing.
        fn disk(&self) -> BTreeMap<String, Disk> {
            fn walk(root: &Path, dir: &Path, found: &mut BTreeMap<String, Disk>) {
                for entry in std::fs::read_dir(dir).expect("a worktree folder") {
                    let entry = entry.expect("a worktree entry");
                    let name = entry.file_name();
                    if dir == root && name == ".git" {
                        continue;
                    }
                    let path = entry.path();
                    let relative = path
                        .strip_prefix(root)
                        .expect("a path inside the worktree")
                        .to_string_lossy()
                        .into_owned();
                    let file_type = entry.file_type().expect("a worktree entry");
                    if file_type.is_dir() {
                        walk(root, &path, found);
                    } else if file_type.is_symlink() {
                        found.insert(
                            relative,
                            Disk::Symlink(
                                std::fs::read_link(&path)
                                    .expect("a symlink")
                                    .to_string_lossy()
                                    .into_owned(),
                            ),
                        );
                    } else {
                        found.insert(
                            relative,
                            Disk::File(std::fs::read(&path).expect("a worktree file")),
                        );
                    }
                }
            }
            let mut found = BTreeMap::new();
            walk(&self.worktree, &self.worktree, &mut found);
            found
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
        fixture.write("kept.txt", "kept\n");
        let _first = fixture.turn(&|f| f.write("a.txt", "a1\n"));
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
        assert_eq!(fixture.file_in(&plan.result_tree, "kept.txt"), "kept\n");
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

    /// The undo of a turn, planned and applied, as a test uses it.
    fn undo(fixture: &Fixture, turn: &(String, String)) -> Applied {
        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(turn))
            .expect("a plan");
        apply_plan(fixture.path(), &plan).expect("an applied plan")
    }

    #[test]
    fn undo_keeps_later_turn_on_other_file() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        fixture.write("b.txt", "b0\n");
        fixture.write("c.txt", "c0\n");
        fixture.commit("base");
        let _first = fixture.turn(&|f| f.write("a.txt", "a1\n"));
        let second = fixture.turn(&|f| f.write("b.txt", "b1\n"));
        let _third = fixture.turn(&|f| f.write("c.txt", "c1\n"));
        let head = fixture.head();
        let index = fixture.index();
        let index_bytes = std::fs::read(&index).expect("the index");
        let index_mtime = std::fs::metadata(&index)
            .expect("the index")
            .modified()
            .expect("an index mtime");
        let config = std::fs::read(fixture.path().join(".git/config")).expect("the configuration");
        let stash = fixture.output(&["rev-parse", "--verify", "--quiet", "refs/stash"]);

        let plan = plan_revert(
            fixture.path(),
            fixture.path(),
            std::slice::from_ref(&second),
        )
        .expect("a plan");
        let applied = apply_plan(fixture.path(), &plan).expect("an applied plan");

        assert_eq!(
            applied,
            Applied::Wrote {
                tree: plan.result_tree.clone()
            }
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("b.txt")).expect("the file"),
            "b0\n",
            "the undone turn's change is gone"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("a.txt")).expect("the file"),
            "a1\n",
            "the earlier turn stays"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("c.txt")).expect("the file"),
            "c1\n",
            "the later turn stays"
        );
        assert_eq!(fixture.head(), head, "the undo moved HEAD");
        // Read before any `git status`: Git refreshes the index's cached stat
        // data when it reports status, which is Git's write and not the undo's.
        assert_eq!(
            std::fs::read(&index).expect("the index"),
            index_bytes,
            "the undo wrote the real index"
        );
        assert_eq!(
            std::fs::metadata(&index)
                .expect("the index")
                .modified()
                .expect("an index mtime"),
            index_mtime,
            "the undo touched the real index"
        );
        assert_eq!(fixture.status(), " M a.txt\n M c.txt");
        assert_eq!(fixture.snapshot(), plan.result_tree);
        assert_eq!(
            std::fs::read(fixture.path().join(".git/config")).expect("the configuration"),
            config,
            "the undo wrote the configuration"
        );
        assert_eq!(
            fixture
                .output(&["rev-parse", "--verify", "--quiet", "refs/stash"])
                .status
                .success(),
            stash.status.success(),
            "the undo wrote the stash"
        );
    }

    #[test]
    fn undo_keeps_a_later_turn_in_another_hunk_of_the_same_file() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "one\ntwo\nthree\nfour\nfive\n");
        fixture.commit("base");
        let first = fixture.turn(&|f| f.write("f.txt", "ONE\ntwo\nthree\nfour\nfive\n"));
        let _second = fixture.turn(&|f| f.write("f.txt", "ONE\ntwo\nthree\nfour\nFIVE\n"));

        let applied = undo(&fixture, &first);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("f.txt")).expect("the file"),
            "one\ntwo\nthree\nfour\nFIVE\n"
        );
    }

    #[test]
    fn undo_refuses_a_conflicted_plan_without_writing() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "one\ntwo\n");
        fixture.commit("base");
        let first = fixture.turn(&|f| f.write("f.txt", "one from the turn\ntwo\n"));
        fixture.write("f.txt", "one from the user\ntwo\n");
        let disk = fixture.disk();
        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&first))
            .expect("a plan");
        assert_eq!(plan.conflicts, vec!["f.txt".to_string()]);

        let error = apply_plan(fixture.path(), &plan).expect_err("a conflicted plan is refused");

        assert!(error.to_string().contains("conflicted"), "{error}");
        assert_eq!(fixture.disk(), disk, "a refused plan wrote the worktree");
    }

    #[test]
    fn apply_refuses_a_plan_that_does_not_match_its_trees() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        fixture.write("b.txt", "b0\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.write("a.txt", "a1\n");
            f.write("b.txt", "b1\n");
        });
        let mut plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
            .expect("a plan");
        assert_eq!(plan.changes.len(), 2);
        plan.changes.remove(0);
        let disk = fixture.disk();

        let error = apply_plan(fixture.path(), &plan).expect_err("an incomplete plan is refused");

        assert!(error.to_string().contains("does not match"), "{error}");
        assert_eq!(fixture.disk(), disk, "a refused plan wrote the worktree");
    }

    #[test]
    fn undo_keeps_the_users_edit_between_turns() {
        let fixture = Fixture::new();
        fixture.write("f.txt", "base\n");
        fixture.write("g.txt", "g base\n");
        fixture.commit("base");
        let first = fixture.turn(&|f| f.write("f.txt", "turn\n"));
        fixture.write("g.txt", "user\n");
        fixture.write("note.txt", "a thought\n");

        let applied = undo(&fixture, &first);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("f.txt")).expect("the file"),
            "base\n"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("g.txt")).expect("the file"),
            "user\n",
            "the user's edit was lost"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("note.txt")).expect("the file"),
            "a thought\n",
            "the user's untracked file was lost"
        );
    }

    #[test]
    fn undo_deletes_the_file_a_turn_created_and_prunes_its_folders() {
        let fixture = Fixture::new();
        let turn = fixture.turn(&|f| f.write("src/new/a.rs", "fn a() {}\n"));
        assert!(fixture.path().join("src/new/a.rs").exists());

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert!(!fixture.path().join("src/new/a.rs").exists());
        assert!(
            !fixture.path().join("src/new").exists(),
            "an empty folder stayed"
        );
        assert!(
            !fixture.path().join("src").exists(),
            "an empty folder stayed"
        );
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_restores_a_deleted_file_with_its_mode() {
        let fixture = Fixture::new();
        #[cfg(unix)]
        {
            fixture.write("script.sh", "#!/bin/sh\necho hi\n");
            fixture.exec("script.sh");
        }
        #[cfg(not(unix))]
        fixture.write("script.sh", "#!/bin/sh\necho hi\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| f.remove("script.sh"));

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("script.sh")).expect("the file"),
            "#!/bin/sh\necho hi\n"
        );
        #[cfg(unix)]
        assert_ne!(
            fixture.mode("script.sh") & 0o111,
            0,
            "the executable bit is gone"
        );
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_restores_a_deleted_file_and_creates_the_folders_it_needs() {
        let fixture = Fixture::new();
        fixture.write("deep/nested/file.txt", "found\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("deep/nested/file.txt");
            std::fs::remove_dir_all(f.path().join("deep")).expect("the emptied folder");
        });

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("deep/nested/file.txt")).expect("the file"),
            "found\n"
        );
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_of_a_turn_that_made_a_file_executable_restores_its_mode() {
        let fixture = Fixture::new();
        fixture.write("run.sh", "#!/bin/sh\n");
        fixture.commit("base");
        #[cfg(unix)]
        let turn = fixture.turn(&|f| f.exec("run.sh"));
        #[cfg(not(unix))]
        let turn = fixture.turn(&|f| f.write("run.sh", "#!/bin/sh\n# changed\n"));

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        #[cfg(unix)]
        {
            assert_eq!(
                fixture.mode("run.sh") & 0o111,
                0,
                "the executable bit stayed"
            );
            assert_eq!(fixture.mode("run.sh") & 0o600, 0o600);
        }
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_reports_stale_and_writes_nothing_when_the_worktree_moved() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| f.write("a.txt", "a1\n"));
        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
            .expect("a plan");
        fixture.write("a.txt", "user\n");
        let current_tree = fixture.snapshot();

        let applied = apply_plan(fixture.path(), &plan).expect("an outcome");

        assert_eq!(applied, Applied::Stale { current_tree });
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("a.txt")).expect("the file"),
            "user\n",
            "a stale plan wrote the worktree"
        );
    }

    #[test]
    fn undo_leaves_untracked_and_ignored_files_alone() {
        let fixture = Fixture::new();
        fixture.write(".gitignore", "*.log\n");
        fixture.write("base.txt", "base\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| f.write("base.txt", "turn\n"));
        std::fs::write(fixture.path().join("scratch.log"), "ignored\n").expect("an ignored file");
        std::fs::write(fixture.path().join("notes.txt"), "untracked\n").expect("an untracked file");

        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
            .expect("a plan");
        assert_eq!(
            plan.changes,
            vec![TreeChange {
                path: "base.txt".to_string(),
                kind: TreeChangeKind::Modified
            }]
        );
        let applied = apply_plan(fixture.path(), &plan).expect("an applied plan");

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("scratch.log")).expect("the ignored file"),
            "ignored\n"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("notes.txt")).expect("the untracked file"),
            "untracked\n"
        );
        assert_eq!(fixture.status(), "?? notes.txt");
    }

    #[cfg(unix)]
    #[test]
    fn undo_restores_a_symlink_a_turn_deleted() {
        let fixture = Fixture::new();
        fixture.write("target.txt", "target\n");
        fixture.symlink("link", "target.txt");
        fixture.commit("base");
        let turn = fixture.turn(&|f| f.remove("link"));

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert!(fixture.is_symlink("link"), "the link is not a symlink");
        assert_eq!(fixture.read_link("link"), "target.txt");
        assert_eq!(fixture.status(), "");
    }

    #[cfg(unix)]
    #[test]
    fn undo_deletes_a_symlink_a_turn_created() {
        let fixture = Fixture::new();
        fixture.write("target.txt", "target\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| f.symlink("link", "target.txt"));

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert!(!fixture.path().join("link").exists());
        assert_eq!(fixture.status(), "");
    }

    #[cfg(unix)]
    #[test]
    fn undo_restores_the_earlier_target_of_a_symlink() {
        let fixture = Fixture::new();
        fixture.write("one.txt", "one\n");
        fixture.write("two.txt", "two\n");
        fixture.symlink("link", "one.txt");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("link");
            f.symlink("link", "two.txt");
        });

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(fixture.read_link("link"), "one.txt");
        assert_eq!(fixture.status(), "");
    }

    #[cfg(unix)]
    #[test]
    fn undo_restores_a_symlink_a_file_replaced() {
        let fixture = Fixture::new();
        fixture.write("target.txt", "target\n");
        fixture.symlink("item", "target.txt");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("item");
            f.write("item", "now a file\n");
        });

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert!(fixture.is_symlink("item"), "the link is not a symlink");
        assert_eq!(fixture.read_link("item"), "target.txt");
        assert_eq!(fixture.status(), "");
    }

    #[cfg(unix)]
    #[test]
    fn undo_restores_a_file_a_symlink_replaced() {
        let fixture = Fixture::new();
        fixture.write("target.txt", "target\n");
        fixture.write("item", "a plain file\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("item");
            f.symlink("item", "target.txt");
        });

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert!(!fixture.is_symlink("item"));
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("item")).expect("the file"),
            "a plain file\n"
        );
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_restores_a_folder_a_file_replaced() {
        let fixture = Fixture::new();
        fixture.write("d/a.txt", "a\n");
        fixture.write("d/b.txt", "b\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("d/a.txt");
            f.remove("d/b.txt");
            std::fs::remove_dir(f.path().join("d")).expect("the emptied folder");
            f.write("d", "now a file\n");
        });

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("d/a.txt")).expect("the file"),
            "a\n"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("d/b.txt")).expect("the file"),
            "b\n"
        );
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_restores_a_file_a_folder_replaced() {
        let fixture = Fixture::new();
        fixture.write("e", "a plain file\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("e");
            f.write("e/one.txt", "one\n");
        });

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert!(!fixture.path().join("e/one.txt").exists());
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("e")).expect("the file"),
            "a plain file\n"
        );
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_refuses_to_replace_a_folder_holding_an_ignored_file() {
        let fixture = Fixture::new();
        fixture.write(".gitignore", "*.log\n");
        fixture.write("d", "a plain file\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("d");
            f.write("d/a.txt", "a\n");
        });
        std::fs::write(fixture.path().join("d/scratch.log"), "ignored\n").expect("an ignored file");
        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
            .expect("a plan");

        let error = apply_plan(fixture.path(), &plan).expect_err("the folder keeps its content");

        assert!(error.to_string().contains("d/scratch.log"), "{error}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("d/scratch.log"))
                .expect("the ignored file"),
            "ignored\n",
            "a refused plan removed an ignored file"
        );
        assert!(fixture.path().join("d/a.txt").exists());
    }

    #[test]
    fn undo_refuses_to_replace_a_folder_holding_an_empty_untracked_folder() {
        let fixture = Fixture::new();
        fixture.write("e", "a plain file\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("e");
            f.write("e/one.txt", "one\n");
        });
        // A folder the user made after the turn. No tree holds it, because Git
        // records no empty folder, so the turn's trees cannot say it is gone.
        std::fs::create_dir(fixture.path().join("e/empty")).expect("an empty folder");
        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
            .expect("a plan");
        assert_eq!(
            plan.changes
                .iter()
                .map(|change| change.path.as_str())
                .collect::<Vec<_>>(),
            vec!["e", "e/one.txt"]
        );

        let error = apply_plan(fixture.path(), &plan).expect_err("the folder keeps its folder");

        assert!(error.to_string().contains("e/empty"), "{error}");
        assert!(
            fixture.path().join("e/empty").is_dir(),
            "a refused plan removed the user's folder"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("e/one.txt")).expect("the turn's file"),
            "one\n",
            "a refused plan removed the turn's file before it refused"
        );
    }

    #[test]
    fn undo_restores_a_file_a_folder_of_folders_replaced() {
        let fixture = Fixture::new();
        fixture.write("e", "a plain file\n");
        fixture.commit("base");
        let turn = fixture.turn(&|f| {
            f.remove("e");
            f.write("e/one/two.txt", "two\n");
        });

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("e")).expect("the file"),
            "a plain file\n"
        );
        assert_eq!(fixture.status(), "");
    }

    #[test]
    fn undo_leaves_an_empty_untracked_folder_beside_what_it_removes() {
        let fixture = Fixture::new();
        let turn = fixture.turn(&|f| f.write("docs/a.md", "a\n"));
        // A folder of the user's own that holds nothing. Git records neither it
        // nor the folder the turn made, so the undo can only leave both alone:
        // the one it walks through is not empty.
        std::fs::create_dir_all(fixture.path().join("docs/other")).expect("an empty folder");

        let applied = undo(&fixture, &turn);

        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        assert!(!fixture.path().join("docs/a.md").exists());
        assert!(
            fixture.path().join("docs/other").is_dir(),
            "the user's empty folder was removed"
        );
    }

    #[test]
    fn apply_refuses_a_plan_path_that_leaves_the_worktree() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        let tree = fixture.snapshot();
        for path in [
            "../escape.rs",
            "src/../../escape.rs",
            "/etc/passwd",
            "",
            "a//b.rs",
            "./a.rs",
            ".git/config",
            "a/.git/b",
        ] {
            let plan = RevertPlan {
                current_tree: tree.clone(),
                result_tree: tree.clone(),
                conflicts: Vec::new(),
                changes: vec![TreeChange {
                    path: path.to_string(),
                    kind: TreeChangeKind::Added,
                }],
            };

            let error = apply_plan(fixture.path(), &plan)
                .expect_err("a path outside the worktree is refused");

            assert!(
                error.to_string().contains("Refusing the undo path"),
                "{path:?}: {error}"
            );
        }
        assert!(!fixture.root().join("escape.rs").exists());
    }

    #[cfg(unix)]
    #[test]
    fn apply_refuses_to_write_through_a_symlinked_folder() {
        let fixture = Fixture::new();
        let outside = fixture.root().join("outside");
        std::fs::create_dir_all(&outside).expect("a folder outside the worktree");
        std::os::unix::fs::symlink(&outside, fixture.path().join("link")).expect("a symlink");
        let tree = fixture.snapshot();
        let plan = RevertPlan {
            current_tree: tree.clone(),
            result_tree: tree,
            conflicts: Vec::new(),
            changes: vec![TreeChange {
                path: "link/out.txt".to_string(),
                kind: TreeChangeKind::Added,
            }],
        };

        let error = apply_plan(fixture.path(), &plan).expect_err("a symlinked folder is refused");

        assert!(error.to_string().contains("symlink"), "{error}");
        assert!(
            !outside.join("out.txt").exists(),
            "the write left the worktree"
        );
    }

    #[test]
    fn apply_refuses_to_write_a_path_the_worktree_ignores() {
        let fixture = Fixture::new();
        fixture.write(".gitignore", "*.log\n");
        fixture.write("base.txt", "base\n");
        fixture.commit("base");
        // Untracked, so the ignore rule that follows covers a file Git does
        // not already track.
        fixture.write("note.txt", "kept\n");
        let turn = fixture.turn(&|f| f.remove("note.txt"));
        fixture.write(".gitignore", "*.log\nnote.txt\n");
        let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
            .expect("a plan");
        assert_eq!(
            plan.changes,
            vec![TreeChange {
                path: "note.txt".to_string(),
                kind: TreeChangeKind::Added
            }],
            "the undo would write the now ignored file"
        );

        let error = apply_plan(fixture.path(), &plan).expect_err("an ignored path is refused");

        assert!(error.to_string().contains("note.txt"), "{error}");
        assert!(
            !fixture.path().join("note.txt").exists(),
            "a refused plan wrote the ignored path"
        );
        assert_eq!(
            std::fs::read_to_string(fixture.path().join(".gitignore")).expect("the file"),
            "*.log\nnote.txt\n"
        );
    }

    #[test]
    fn apply_refuses_to_restore_a_nested_repository() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "a0\n");
        let tree = fixture.snapshot();
        let head = fixture.head();
        let index = fixture.root().join("gitlink-index");
        crate::git::run_index(fixture.path(), &index, &["read-tree", &tree]).expect("a tree");
        crate::git::run_index(
            fixture.path(),
            &index,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{head},vendor"),
            ],
        )
        .expect("a gitlink");
        let with_gitlink =
            crate::git::run_index(fixture.path(), &index, &["write-tree"]).expect("a tree");
        std::fs::remove_file(&index).expect("the private index");
        let plan = RevertPlan {
            current_tree: tree,
            result_tree: with_gitlink,
            conflicts: Vec::new(),
            changes: vec![TreeChange {
                path: "vendor".to_string(),
                kind: TreeChangeKind::Added,
            }],
        };

        let error = apply_plan(fixture.path(), &plan).expect_err("a gitlink is refused");

        assert!(error.to_string().contains("nested repository"), "{error}");
        assert!(!fixture.path().join("vendor").exists());
    }

    /// A generated edit history: the files the history starts from, one turn
    /// per generated path, and a path outside every turn that the user edits
    /// between turns. The paths are distinct by construction, so every merge
    /// in these properties is the clean case the engine covers, and a turn's
    /// effect is always known exactly.
    #[derive(Debug)]
    struct Scenario {
        base: BTreeMap<String, String>,
        turns: Vec<(String, Option<String>)>,
        user: (String, String),
    }

    /// Three to five distinct paths: all but the last two carry the turns, the
    /// second to last is a file no turn names, and the last is the user's.
    fn arb_scenario() -> impl Strategy<Value = Scenario> {
        prop::collection::hash_set(crate::test_support::arb_path(), 3..=5).prop_flat_map(|paths| {
            let mut paths: Vec<String> = paths.into_iter().collect();
            paths.sort();
            let count = paths.len();
            (
                prop::collection::vec((any::<bool>(), crate::test_support::arb_file_body()), count),
                prop::collection::vec(
                    (any::<bool>(), crate::test_support::arb_file_body()),
                    count - 2,
                ),
            )
                .prop_map(move |(base_spec, turn_specs)| {
                    let mut base = BTreeMap::new();
                    for (index, (present, body)) in base_spec.iter().enumerate() {
                        // The file no turn names is always there, so every
                        // history has a path outside its turns to compare.
                        if *present || index + 2 == count {
                            base.insert(paths[index].clone(), body.clone());
                        }
                    }
                    let mut turns = Vec::new();
                    for (index, (writes, body)) in turn_specs.iter().enumerate() {
                        let path = paths[index].clone();
                        // A turn writes its path, or deletes the file it
                        // found there; a path the base lacks gets a body.
                        let edit = if *writes || !base.contains_key(&path) {
                            Some(body.clone())
                        } else {
                            None
                        };
                        turns.push((path, edit));
                    }
                    let user = (
                        paths[count - 1].clone(),
                        format!("{}\nuser", base_spec[count - 1].1),
                    );
                    Scenario { base, turns, user }
                })
        })
    }

    /// Writes the scenario into the fixture as a committed base plus one turn
    /// per edit, the user's edit landing after the first turn's snapshot so no
    /// turn contains it. Returns the turns' `(before, after)` pairs.
    fn build_history(fixture: &Fixture, scenario: &Scenario) -> Vec<(String, String)> {
        for (path, body) in &scenario.base {
            fixture.write(path, body);
        }
        fixture.commit("base");
        let mut turns = Vec::new();
        for (index, (path, edit)) in scenario.turns.iter().enumerate() {
            // A lane records a turn's before tree when the turn starts, so a
            // user edit made between turns is in the next turn's before tree
            // and is not one of its changes.
            let before = fixture.snapshot();
            match edit {
                Some(body) => fixture.write(path, body),
                None => fixture.remove(path),
            }
            let after = fixture.snapshot();
            turns.push((before, after));
            if index == 0 {
                fixture.write(&scenario.user.0, &scenario.user.1);
            }
        }
        turns
    }

    /// Plans and applies a clean undo, the way the service will. A conflict
    /// here means the scenario generator built overlapping turns, which is a
    /// bug in the property and not in the engine.
    fn planned_and_applied(fixture: &Fixture, turns: &[(String, String)]) -> RevertPlan {
        let plan = plan_revert(fixture.path(), fixture.path(), turns).expect("a plan");
        assert!(
            plan.is_clean(),
            "a distinct-path history conflicted on {:?}",
            plan.conflicts
        );
        let applied = apply_plan(fixture.path(), &plan).expect("an applied plan");
        assert!(matches!(applied, Applied::Wrote { .. }), "{applied:?}");
        plan
    }

    /// The worktree as text files, for comparing against a replayed history.
    fn text_files(disk: &BTreeMap<String, Disk>) -> BTreeMap<String, String> {
        disk.iter()
            .map(|(path, entry)| match entry {
                Disk::File(bytes) => (
                    path.clone(),
                    String::from_utf8(bytes.clone()).expect("a generated file is text"),
                ),
                Disk::Symlink(target) => panic!("unexpected symlink {path} -> {target}"),
            })
            .collect()
    }

    /// An undo case writes a committed history, snapshots two or three turns,
    /// merges each of them and applies the result, all through real git; four
    /// cases run by default and the full set under `slow-props`.
    fn case_config() -> proptest::test_runner::Config {
        proptest::test_runner::Config {
            cases: if cfg!(feature = "slow-props") { 24 } else { 4 },
            ..proptest::test_runner::Config::default()
        }
    }

    proptest! {
        #![proptest_config(case_config())]

        /// Whatever shape the folder a turn left where a file was, the undo
        /// either writes the tree it planned or writes nothing at all: a
        /// refusal is never a half-written worktree, and a folder the plan
        /// cannot account for is still there afterwards.
        #[test]
        fn an_undo_that_is_refused_leaves_the_worktree_alone(
            entries in prop::collection::vec(
                (
                    prop::sample::select(vec!["one", "two", "three", "keep"]),
                    prop::option::of(crate::test_support::arb_file_body()),
                ),
                0..=3,
            )
        ) {
            let mut seen = HashSet::new();
            let entries: Vec<(String, Option<String>)> = entries
                .into_iter()
                .filter(|(name, _)| seen.insert(name.to_string()))
                .map(|(name, body)| (name.to_string(), body))
                .collect();
            let fixture = Fixture::new();
            fixture.write("e", "a plain file\n");
            fixture.commit("base");
            let turn = fixture.turn(&|f| {
                f.remove("e");
                for (name, body) in &entries {
                    let path = format!("e/{name}");
                    match body {
                        Some(body) => f.write(&path, body),
                        // Git records no empty folder, so the plan can know
                        // nothing about this one.
                        None => std::fs::create_dir_all(f.path().join(&path)).expect("a folder"),
                    }
                }
            });
            let plan = plan_revert(fixture.path(), fixture.path(), std::slice::from_ref(&turn))
                .expect("a plan");
            let before = fixture.disk();
            let folders: Vec<String> = entries
                .iter()
                .filter(|(_, body)| body.is_none())
                .map(|(name, _)| format!("e/{name}"))
                .collect();

            match apply_plan(fixture.path(), &plan) {
                Ok(Applied::Wrote { tree }) => {
                    prop_assert_eq!(&tree, &plan.result_tree);
                    prop_assert_eq!(fixture.snapshot(), plan.result_tree.clone());
                }
                Ok(Applied::Stale { .. }) => {
                    prop_assert!(false, "a plan against its own worktree went stale");
                }
                Err(_) => {
                    prop_assert_eq!(
                        fixture.disk(),
                        before,
                        "a refused plan changed the worktree"
                    );
                    for folder in &folders {
                        prop_assert!(
                            fixture.path().join(folder).is_dir(),
                            "a refused plan removed {}",
                            folder
                        );
                    }
                }
            }
        }

        /// Undo then restore: recording the pre-undo tree as the restore point
        /// and merging it back gives exactly the tree the worktree held.
        #[test]
        fn undo_then_restore_returns_the_exact_pre_undo_tree(scenario in arb_scenario()) {
            let fixture = Fixture::new();
            let turns = build_history(&fixture, &scenario);
            let plan = planned_and_applied(&fixture, &turns);
            let current = fixture.snapshot();
            prop_assert_eq!(&current, &plan.result_tree);

            // The service records the worktree's pre-undo tree as the restore
            // point; merging it back must return to exactly that tree.
            let restored = merge_trees(fixture.path(), &plan.result_tree, &current, &plan.current_tree)
                .expect("a restore merge");

            match restored {
                MergeResult::Clean { tree } => prop_assert_eq!(tree, plan.current_tree.clone()),
                MergeResult::Conflicts { files, .. } => {
                    prop_assert!(false, "the restore conflicted on {:?}", files);
                }
            }
        }

        #[test]
        fn undo_leaves_files_no_turn_touched_unchanged(scenario in arb_scenario()) {
            let fixture = Fixture::new();
            let turns = build_history(&fixture, &scenario);
            let touched = scenario
                .turns
                .iter()
                .map(|(path, _)| path.as_str())
                .collect::<HashSet<_>>();
            let before = fixture.disk();

            planned_and_applied(&fixture, &turns);

            let after = fixture.disk();
            for (path, entry) in &before {
                if !touched.contains(path.as_str()) {
                    prop_assert_eq!(
                        after.get(path),
                        Some(entry),
                        "{} changed without a turn naming it",
                        path
                    );
                }
            }
        }

        #[test]
        fn undo_keeps_a_user_edit_made_between_turns(scenario in arb_scenario()) {
            let fixture = Fixture::new();
            let turns = build_history(&fixture, &scenario);

            planned_and_applied(&fixture, &turns);

            let disk = fixture.disk();
            prop_assert_eq!(
                disk.get(&scenario.user.0),
                Some(&Disk::File(scenario.user.1.clone().into_bytes())),
                "the user's edit to {} was lost",
                scenario.user.0
            );
        }

        #[test]
        fn undo_of_one_turn_equals_the_history_replayed_without_it(scenario in arb_scenario()) {
            let fixture = Fixture::new();
            let turns = build_history(&fixture, &scenario);

            planned_and_applied(&fixture, &turns[..1]);

            // The first turn is the one the replay leaves out; the ones after
            // it run as they did.
            let mut expected = scenario.base.clone();
            for (path, edit) in &scenario.turns[1..] {
                match edit {
                    Some(body) => {
                        expected.insert(path.clone(), body.clone());
                    }
                    None => {
                        expected.remove(path);
                    }
                }
            }
            expected.insert(scenario.user.0.clone(), scenario.user.1.clone());
            prop_assert_eq!(text_files(&fixture.disk()), expected);
        }
    }
}
