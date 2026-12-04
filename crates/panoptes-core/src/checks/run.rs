//! Running a check on the turn's exact tree.
//!
//! A check answers a claim about the work one turn did, so it has to run on
//! that work and nothing else: not on the lane's worktree, which may already
//! hold later edits, and never on the user's checkout. The turn's `after_tree`
//! is committed under Panoptes' own identity and checked out into a disposable
//! worktree at `<app data>/checks/<lane>-<turn>-<project>`, the user's untracked
//! files listed in the project's `copy_files` are copied in, and the command
//! discovery finds *in that tree* runs there, at a low priority and under a
//! deadline.
//!
//! The user's repository only gains administrative records: a temporary
//! worktree with its own index. HEAD, the branch, the real index, the stash and
//! the configuration are never touched, and the worktree is removed when the
//! check ends. A run interrupted by a crash leaves its tree behind, so the app
//! sweeps the checks folder when it starts ([`sweep`]).
//!
//! # What a check may answer
//!
//! A command that succeeds answers that the claim held. A command that runs and
//! fails answers that it is false. Everything else is [`Unavailable`]: the
//! deadline passed, something the command needs is not installed, or its tree
//! could not be put on disk. Panoptes never installs dependencies, so a missing
//! toolchain is missing evidence, and never a false claim.
//!
//! # The command's environment
//!
//! The command line is run by `/bin/sh -c`, so an override may hold flags and
//! pipes exactly as the repository writes them. It inherits Panoptes' own
//! environment and adds nothing to it: an installed build has already merged
//! the user's login shell `PATH` ([`crate::shell_path`]), so a check finds the
//! same `pnpm`, `cargo` or `make` the agent does. A result keeps its last
//! [`OUTPUT_LINES`] lines, each cut at [`OUTPUT_LINE_BYTES`], so a command that
//! prints for an hour costs a page; the runner holds nothing else of it, and no
//! output reaches the store or the event log.

use std::collections::{HashSet, VecDeque};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::Context;

use super::CheckKind;
use super::discover::{self, CheckRequest, DiscoveredCheck, FileTree};
use crate::git::OutputSink;
use crate::git::capture_within;
use crate::git::run;
use crate::git::trees::synthetic_commit;
use crate::lanes::copy_configured_files;
use crate::store::Project;

/// The deadline for one check: ten minutes, which is long for the tests of one
/// repository and short enough that a hung command is not left running.
pub const TIMEOUT: Duration = Duration::from_secs(600);

/// How many lines of a command's output a result keeps. The claim row expands
/// these; nothing more is kept, and no output reaches the store or the log.
pub const OUTPUT_LINES: usize = 200;

/// How much of one line a result keeps. A command can print a single line of
/// any length (a minified bundle, one long record), so a line is cut here: a
/// result costs [`OUTPUT_LINES`] lines whether the command printed a page or a
/// gigabyte, and the runner holds no more of the output than that.
const OUTPUT_LINE_BYTES: usize = 4096;

/// The priority a check runs at. A positive value is a lower priority, so a
/// check never competes with the agent or the window, and every process the
/// command starts inherits it.
const NICENESS: i32 = 10;

/// How many checks may run at once in all. Together with one check per
/// repository it keeps a set of checks from loading the machine the agent and
/// the window are working on.
const MAX_CONCURRENT: usize = 2;

/// What a check found on the turn's tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOutcome {
    /// The command succeeded: the claim held.
    Held,
    /// The command ran and failed: the claim is false.
    False,
    /// The command could not answer the claim, and the claim is unanswered
    /// rather than false.
    Unavailable(Unavailable),
}

/// Why a check could not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// The command passed the runner's deadline and was stopped, with every
    /// process it started.
    TimedOut,
    /// Something the command needs is not installed. Panoptes never installs
    /// dependencies itself, so this is no evidence that the claim is false.
    DependenciesMissing,
    /// The turn's tree could not be put on disk, or the command could not be
    /// started at all.
    CouldNotRun,
}

impl Unavailable {
    /// The short reason a claim row states.
    pub fn reason(self) -> &'static str {
        match self {
            Unavailable::TimedOut => "timed out",
            Unavailable::DependenciesMissing => "dependencies not installed",
            Unavailable::CouldNotRun => "the check could not run",
        }
    }
}

/// One check run, or the answer it could not give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    /// The claim kind this answer is about.
    pub kind: CheckKind,
    /// The command discovery answered with, or `None` when the tree could not
    /// be prepared before discovery could read it.
    pub check: Option<DiscoveredCheck>,
    /// What the check found.
    pub outcome: CheckOutcome,
    /// The command's last lines, at most [`OUTPUT_LINES`] and each at most
    /// [`OUTPUT_LINE_BYTES`]. Held in memory for the caller and never written
    /// anywhere else.
    pub output: Vec<String>,
}

impl CheckResult {
    /// An answer that says nothing about the claim, with `output` as the only
    /// detail there is to show.
    fn unavailable(kind: CheckKind, reason: Unavailable, output: Vec<String>) -> Self {
        Self {
            kind,
            check: None,
            outcome: CheckOutcome::Unavailable(reason),
            output,
        }
    }
}

/// The turn's tree, and the repository whose objects hold it.
#[derive(Clone, Copy)]
pub struct CheckTarget<'a> {
    /// The lane's name, which names the disposable folder.
    pub lane: &'a str,
    /// The turn's number within that lane.
    pub turn: u32,
    /// The project whose repository holds the tree and whose `copy_files` the
    /// check needs.
    pub project: &'a Project,
    /// The turn's `after_tree`: the exact code the turn left behind.
    pub tree: &'a str,
}

/// Runs a discovered command on a materialised tree.
///
/// One runner is shared by every check of one Panoptes, so its folder and its
/// limits outlive a single run. Clones share both: checks of one repository run
/// one after the other, and at most two run at once.
#[derive(Clone)]
pub struct CheckRunner {
    /// The checks folder, normally `<app data>/checks`.
    root: PathBuf,
    /// How long one command may run.
    timeout: Duration,
    /// One check per repository and two in all, however many runners ask.
    limits: Arc<Limits>,
}

impl CheckRunner {
    /// A runner whose disposable trees live under `root`, which is the app data
    /// folder's `checks` folder.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            timeout: TIMEOUT,
            limits: Arc::new(Limits::new()),
        }
    }

    /// The same runner under a different deadline, for a caller with its own
    /// idea of how long is too long.
    pub fn with_timeout(root: PathBuf, timeout: Duration) -> Self {
        Self {
            root,
            timeout,
            limits: Arc::new(Limits::new()),
        }
    }

    /// Answers `request` on the tree `target` names, or `None` when the tree
    /// defines no command for the claim and it stays unchecked.
    pub fn run(&self, target: &CheckTarget<'_>, request: &CheckRequest) -> Option<CheckResult> {
        let repo = Path::new(&target.project.repo);
        // Declared before the tree: locals drop in reverse, so the tree is gone
        // before the next check of this repository may start.
        let _slot = self.limits.acquire(&target.project.repo);
        let folder = self
            .root
            .join(folder_name(target.lane, target.turn, target.project.id));
        let prepared = match self.prepare(repo, target, &folder) {
            Ok(prepared) => prepared,
            Err(error) => {
                return Some(CheckResult::unavailable(
                    request.kind(),
                    Unavailable::CouldNotRun,
                    vec![format!("{error:#}")],
                ));
            }
        };
        // Discovery reads the tree the check runs on, not the user's checkout:
        // a command the turn's own code does not define cannot answer it.
        let found = discover::discover(&DiskTree::new(prepared.path()), request)?;
        let (outcome, output) = self.execute(prepared.path(), &found);
        Some(CheckResult {
            kind: found.kind,
            check: Some(found),
            outcome,
            output,
        })
    }

    /// Puts the turn's tree on disk with the user's local files, and answers
    /// with the tree that removes itself when the check ends.
    fn prepare(
        &self,
        repo: &Path,
        target: &CheckTarget<'_>,
        folder: &Path,
    ) -> anyhow::Result<Prepared> {
        std::fs::create_dir_all(&self.root)
            .with_context(|| format!("Could not create {}", self.root.display()))?;
        // A folder already at this name is left over from an earlier run of the
        // same turn and check; it goes before this one takes its place.
        remove_tree(repo, folder)?;
        let commit = synthetic_commit(repo, target.tree, &[])?;
        run(
            repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                &folder.to_string_lossy(),
                &commit,
            ],
        )?;
        let prepared = Prepared {
            repo: repo.to_path_buf(),
            folder: folder.to_path_buf(),
        };
        copy_configured_files(target.project, prepared.path())?;
        Ok(prepared)
    }

    /// Runs the discovered command where discovery said it runs, and reads the
    /// answer out of its exit status and the tail the sinks kept.
    fn execute(&self, tree: &Path, check: &DiscoveredCheck) -> (CheckOutcome, Vec<String>) {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(&check.command)
            .current_dir(tree.join(&check.directory));
        lower_priority(&mut command);
        match capture_within(
            &mut command,
            self.timeout,
            OutputTail::new(),
            OutputTail::new(),
        ) {
            Ok(Some(captured)) => {
                let code = captured.status.code();
                let outcome = if captured.status.success() {
                    CheckOutcome::Held
                } else if captured.stdout.missing_dependency(code)
                    || captured.stderr.missing_dependency(code)
                {
                    CheckOutcome::Unavailable(Unavailable::DependenciesMissing)
                } else {
                    CheckOutcome::False
                };
                let output = kept_lines(captured.stdout.into_lines(), captured.stderr.into_lines());
                (outcome, output)
            }
            // The deadline cut the command off, so its output ends wherever the
            // kill landed and is not an answer about the tree.
            Ok(None) => (CheckOutcome::Unavailable(Unavailable::TimedOut), Vec::new()),
            Err(error) => (
                CheckOutcome::Unavailable(Unavailable::CouldNotRun),
                vec![format!("{error:#}")],
            ),
        }
    }
}

/// Which repositories are being checked and how many checks run in all.
#[derive(Debug, Default)]
struct Running {
    repositories: HashSet<String>,
    total: usize,
}

/// The check limits: one check per repository at a time, and two in all. A
/// check that cannot start waits for a slot rather than being dropped, because
/// the answer is still wanted once the machine is free.
struct Limits {
    state: Mutex<Running>,
    free: Condvar,
}

impl Limits {
    fn new() -> Self {
        Self {
            state: Mutex::new(Running::default()),
            free: Condvar::new(),
        }
    }

    /// The slot for `repository`, waiting until no check of that repository
    /// runs and fewer than [`MAX_CONCURRENT`] run in all.
    fn acquire(self: &Arc<Self>, repository: &str) -> Slot {
        let mut state = self.lock();
        loop {
            if take(&mut state, repository) {
                return Slot {
                    limits: Arc::clone(self),
                    repository: repository.to_string(),
                };
            }
            state = self
                .free
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    fn release(&self, repository: &str) {
        {
            let mut state = self.lock();
            state.repositories.remove(repository);
            state.total = state.total.saturating_sub(1);
        }
        // Both a check of this repository and a check of any other may now
        // find room, so every waiter looks again.
        self.free.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Running> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Records a check of `repository` as running when there is room for it.
fn take(state: &mut Running, repository: &str) -> bool {
    if state.total >= MAX_CONCURRENT || state.repositories.contains(repository) {
        return false;
    }
    state.total += 1;
    state.repositories.insert(repository.to_string());
    true
}

/// One running check's claim on its repository and on a share of the machine.
struct Slot {
    limits: Arc<Limits>,
    repository: String,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.limits.release(&self.repository);
    }
}

/// A materialised turn tree that removes itself, so a check that fails, times
/// out or panics on the way leaves nothing behind.
struct Prepared {
    repo: PathBuf,
    folder: PathBuf,
}

impl Prepared {
    fn path(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        // A tree whose removal fails here is still removed by the sweep at the
        // next start, so this reports the failure and carries on.
        if let Err(error) = remove_tree(&self.repo, &self.folder) {
            eprintln!(
                "Could not remove check tree {}: {error:#}",
                self.folder.display()
            );
        }
    }
}

/// Removes one check tree and the administrative record Git keeps for it. A
/// tree Git no longer recognises is deleted from disk and its stale record
/// pruned, so no leftovers accumulate in the user's repository.
fn remove_tree(repo: &Path, folder: &Path) -> anyhow::Result<()> {
    if !folder.exists() {
        return Ok(());
    }
    if run(
        repo,
        &["worktree", "remove", "--force", &folder.to_string_lossy()],
    )
    .is_ok()
    {
        return Ok(());
    }
    std::fs::remove_dir_all(folder)
        .with_context(|| format!("Could not remove {}", folder.display()))?;
    run(repo, &["worktree", "prune"]).map(|_| ())
}

/// The repository a check tree belongs to, read from the link Git writes into
/// it: `<repo>/.git/worktrees/<name>`. A tree whose link is gone names no
/// repository, which is why it is only deleted from disk.
fn owning_repo(folder: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(folder.join(".git")).ok()?;
    let git_dir = Path::new(link.trim().strip_prefix("gitdir: ")?);
    let common = git_dir
        .ancestors()
        .find(|path| path.file_name() == Some(OsStr::new(".git")))?;
    common.parent().map(Path::to_path_buf)
}

/// The disposable folder's name inside the checks folder: the lane, the turn
/// and the project, so a leftover names what it was checking.
///
/// A lane name comes from the store and a check tree must stay under the checks
/// folder, so every character that could climb out of it or read as a path is
/// replaced. A slug is already all letters, digits and dashes and passes
/// through unchanged.
fn folder_name(lane: &str, turn: u32, project: i64) -> String {
    let lane: String = lane
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect();
    format!("{lane}-{turn}-{project}")
}

/// A repository tree as it sits on disk: the materialised check tree, which is
/// what discovery reads.
pub struct DiskTree {
    root: PathBuf,
}

impl DiskTree {
    /// The tree checked out at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl FileTree for DiskTree {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(path)).ok()
    }

    fn paths_named(&self, name: &str) -> Vec<String> {
        let mut found = Vec::new();
        collect_named(&self.root, &self.root, name, &mut found);
        found.sort();
        found
    }
}

/// Every file named `name` under `directory`, as `/`-separated paths from
/// `root`. Git's own folder is skipped, and a symbolic link is never followed:
/// a check tree holds no links of its own, and following one could leave the
/// tree or loop forever.
fn collect_named(root: &Path, directory: &Path, name: &str, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            if entry.file_name() != OsStr::new(".git") {
                collect_named(root, &path, name, found);
            }
        } else if file_type.is_file()
            && entry.file_name() == OsStr::new(name)
            && let Ok(relative) = path.strip_prefix(root)
        {
            found.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// The priority a check runs at: [`NICENESS`], or the priority Panoptes itself
/// inherited when that is already the lower of the two. A check therefore never
/// runs at a higher priority than the process around it, and its own value does
/// not depend on what it inherited.
fn check_priority(inherited: i32) -> i32 {
    inherited.max(NICENESS)
}

/// Runs `command` at a lower priority. The value is inherited by everything the
/// command starts, so a check's compilers and test runners stay quiet too, and a
/// child that cannot be given it fails to start rather than running beside the
/// agent at full speed.
fn lower_priority(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: the child runs these calls, which are async-signal-safe,
        // before it execs the command; nothing else happens in between.
        unsafe {
            command.pre_exec(|| {
                // `setpriority` sets the value outright, where `nice` adds to
                // whatever the child inherited: a check started by a Panoptes
                // that is already lowered would ask for the sum of the two and
                // land at a priority nobody chose.
                let target = check_priority(libc::getpriority(libc::PRIO_PROCESS, 0));
                if libc::setpriority(libc::PRIO_PROCESS, 0, target) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = command;
    }
}

/// What one stream of a running check keeps while the runner drains it: the
/// last [`OUTPUT_LINES`] lines for the claim row, and whether the stream said
/// something the check needs is missing, which is a fact about the whole run
/// and not only about its tail. Both are bounded, so a check that prints for
/// ten minutes costs the same as one that prints a page.
struct OutputTail {
    /// The complete lines kept, oldest first.
    lines: VecDeque<String>,
    /// The line being read, cut at [`OUTPUT_LINE_BYTES`].
    line: Vec<u8>,
    /// The end of what was scanned for a missing-dependency phrase, so a phrase
    /// split across two reads is still found.
    carried: Vec<u8>,
    /// Whether one of the [`MISSING_DEPENDENCIES`] phrases has been read.
    missing_dependency: bool,
    /// Whether a line said what make says for a program it cannot find.
    make_missing: bool,
}

impl OutputTail {
    fn new() -> Self {
        Self {
            lines: VecDeque::new(),
            line: Vec::new(),
            carried: Vec::new(),
            missing_dependency: false,
            make_missing: false,
        }
    }

    /// The lines kept, oldest first. A line the command left unfinished counts
    /// as one, as it does in a file that does not end in a newline.
    fn into_lines(mut self) -> Vec<String> {
        if !self.line.is_empty() {
            self.end_line();
        }
        self.lines.into()
    }

    /// Whether this stream says the command never reached the repository's own
    /// work because a program or package it needs is not installed.
    fn missing_dependency(&self, code: Option<i32>) -> bool {
        code == Some(127) || self.missing_dependency || self.make_missing
    }

    /// Keeps the line being read, blank or not, and starts the next one.
    fn end_line(&mut self) {
        let line = String::from_utf8_lossy(&self.line).into_owned();
        self.line.clear();
        // GNU make execs a simple recipe itself, so a program it cannot find is
        // reported on make's own line rather than by a shell. Only that line
        // counts: a compiler printing the same words reports a build failure the
        // turn caused.
        if !self.make_missing {
            let lowered = line.to_ascii_lowercase();
            let lowered = lowered.trim_end();
            self.make_missing =
                lowered.starts_with("make: ") && lowered.ends_with(": no such file or directory");
        }
        if self.lines.len() == OUTPUT_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// Scans `bytes` for the phrases in [`MISSING_DEPENDENCIES`], lowercased as
    /// the whole text was before, and carries the end of this read so a phrase
    /// split across two reads is still found.
    fn watch_dependency(&mut self, bytes: &[u8]) {
        if self.missing_dependency {
            return;
        }
        let mut scanned = std::mem::take(&mut self.carried);
        scanned.extend(bytes.iter().map(u8::to_ascii_lowercase));
        self.missing_dependency = MISSING_DEPENDENCIES
            .iter()
            .any(|marker| contains(&scanned, marker.as_bytes()));
        let carried = LONGEST_MARKER.saturating_sub(1).min(scanned.len());
        scanned.drain(..scanned.len() - carried);
        self.carried = scanned;
    }
}

impl OutputSink for OutputTail {
    fn write(&mut self, bytes: &[u8]) {
        self.watch_dependency(bytes);
        for byte in bytes {
            match byte {
                b'\n' => self.end_line(),
                _ if self.line.len() < OUTPUT_LINE_BYTES => self.line.push(*byte),
                // The rest of a line this long is not kept: a result holds a
                // page whatever the command printed.
                _ => {}
            }
        }
    }
}

/// The last [`OUTPUT_LINES`] lines the command wrote, in the order a reader
/// would see them: its standard output, then the errors it reported.
fn kept_lines(stdout: Vec<String>, stderr: Vec<String>) -> Vec<String> {
    let mut lines = stdout;
    lines.extend(stderr);
    let start = lines.len().saturating_sub(OUTPUT_LINES);
    lines.drain(..start);
    lines
}

/// Whether `haystack` holds `needle` as a run of bytes.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// The output shapes that mean the command never reached the repository's own
/// work because a program or package it needs is not installed.
///
/// These are exact phrases, not guesses about failure: a compiler that cannot
/// find a header reports a build failure the turn caused, and stays false. The
/// exit status 127 is the shell's "there is no such program", which is the same
/// missing evidence whatever the shell printed.
const MISSING_DEPENDENCIES: [&str; 7] = [
    "command not found",
    "cannot find module",
    "module_not_found",
    "modulenotfounderror",
    "no module named",
    "no required module provides package",
    "could not determine executable to run",
];

/// The longest phrase in [`MISSING_DEPENDENCIES`]: how much of a read's end a
/// scan has to carry to find a phrase split across two reads.
const LONGEST_MARKER: usize = {
    let mut longest = 0;
    let mut index = 0;
    while index < MISSING_DEPENDENCIES.len() {
        if MISSING_DEPENDENCIES[index].len() > longest {
            longest = MISSING_DEPENDENCIES[index].len();
        }
        index += 1;
    }
    longest
};

/// Removes every check tree an earlier run left behind, for the app to call on
/// startup.
pub fn sweep(root: &Path) -> Sweep {
    let mut sweep = Sweep::default();
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return sweep,
        Err(error) => {
            sweep
                .failures
                .push(format!("Could not read {}: {error}", root.display()));
            return sweep;
        }
    };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    for folder in folders {
        let removed = match owning_repo(&folder) {
            Some(repo) => remove_tree(&repo, &folder),
            // Nothing names this folder's repository, so nothing is left to
            // clean up in one: the folder itself is all that remains.
            None => std::fs::remove_dir_all(&folder)
                .with_context(|| format!("Could not remove {}", folder.display())),
        };
        match removed {
            Ok(()) if !folder.exists() => sweep.removed += 1,
            Ok(()) => sweep
                .failures
                .push(format!("{} is still there", folder.display())),
            Err(error) => sweep
                .failures
                .push(format!("Could not remove {}: {error:#}", folder.display())),
        }
    }
    sweep
}

/// What a sweep did: how many folders it removed, and what it could not.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Sweep {
    /// The check trees removed, each one a run that ended before its own
    /// cleanup.
    pub removed: usize,
    /// One line per folder that stayed, for the app to report.
    pub failures: Vec<String>,
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use proptest::prelude::*;

    use super::*;
    use crate::store::ProjectSettings;

    /// A tiny repository committed one state after another. Each state's tree
    /// is exactly what a turn's `after_tree` holds, and the user's checkout
    /// stays at the last state while every check runs on an earlier one.
    struct Fixture {
        _dir: tempfile::TempDir,
        checks: PathBuf,
        repo: PathBuf,
        project: Project,
        /// A path both checks of the concurrency test share, so two checks
        /// running together cannot both take it.
        guard: PathBuf,
        trees: BTreeMap<&'static str, String>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temporary folder created");
            let root = std::fs::canonicalize(dir.path()).expect("temporary folder resolved");
            let repo = root.join("app");
            std::fs::create_dir_all(&repo).expect("repository folder created");
            git(&repo, &["init", "--quiet", "--initial-branch=trunk"]);
            git(&repo, &["config", "user.name", "Test"]);
            git(&repo, &["config", "user.email", "test@example.com"]);
            std::fs::write(repo.join(".gitignore"), ".env\n").expect("ignore file written");

            let guard = root.join("check-guard");
            let states: Vec<(&'static str, String)> = vec![
                ("passing", "test:\n\t@echo all tests pass\n".to_string()),
                (
                    "failing",
                    "test:\n\t@echo failing tests >&2; exit 1\n".to_string(),
                ),
                ("slow", "test:\n\t@sleep 30\n".to_string()),
                ("missing-deps", "test:\n\t@vitest run\n".to_string()),
                ("prints-path", "test:\n\t@pwd\n".to_string()),
                (
                    "both-streams",
                    "test:\n\t@echo out; echo err >&2\n".to_string(),
                ),
                (
                    "long-line",
                    "test:\n\t@printf 'x%.0s' $$(seq 1 20000); echo\n".to_string(),
                ),
                (
                    "floods",
                    "test:\n\t@i=1; while [ $$i -le 20000 ]; do echo \"line $$i of a long run\"; i=$$((i+1)); done\n"
                        .to_string(),
                ),
                ("priority", "test:\n\t@ps -o nice= -p $$$$\n".to_string()),
                (
                    "copy-files",
                    "test:\n\t@test -f .env && echo config present\n".to_string(),
                ),
                (
                    "many-lines",
                    "test:\n\t@i=1; while [ $$i -le 250 ]; do echo \"line $$i\"; i=$$((i+1)); done\n"
                        .to_string(),
                ),
                (
                    "guard",
                    format!(
                        "test:\n\t@mkdir {0} || exit 9; sleep 0.2; rmdir {0}\n",
                        guard.display()
                    ),
                ),
            ];
            let mut trees = BTreeMap::new();
            for (name, makefile) in states {
                std::fs::write(repo.join("Makefile"), makefile).expect("Makefile written");
                trees.insert(name, commit(&repo, name));
            }
            // A tree in which the repository defines no command at all.
            std::fs::remove_file(repo.join("Makefile")).expect("Makefile removed");
            trees.insert("no-command", commit(&repo, "no command"));

            std::fs::write(repo.join(".env"), "SECRET=1\n").expect("local config written");
            Self {
                checks: root.join("checks"),
                project: Project {
                    id: 7,
                    repo: repo.to_string_lossy().into_owned(),
                    settings: ProjectSettings {
                        name: "App".into(),
                        base_branch: "trunk".into(),
                        copy_files: vec![".env".into(), "missing".into()],
                        setup: None,
                    },
                },
                repo,
                guard,
                trees,
                _dir: dir,
            }
        }

        fn tree(&self, name: &str) -> &str {
            &self.trees[name]
        }

        /// The same project, without the local files a check copies in.
        fn bare_project(&self) -> Project {
            let mut project = self.project.clone();
            project.settings.copy_files.clear();
            project
        }
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        // Panoptes' own command scrubbing matters here: without it a GIT_DIR
        // inherited from a hook would send every fixture write elsewhere.
        let output = crate::git::command()
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git started");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn commit(repo: &Path, message: &str) -> String {
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "--quiet", "-m", message]);
        git(repo, &["rev-parse", "HEAD^{tree}"])
    }

    fn runner(f: &Fixture) -> CheckRunner {
        CheckRunner::new(f.checks.clone())
    }

    fn check(runner: &CheckRunner, project: &Project, tree: &str) -> Option<CheckResult> {
        runner.run(
            &CheckTarget {
                lane: "fix-login",
                turn: 4,
                project,
                tree,
            },
            &CheckRequest::new(CheckKind::Tests, None),
        )
    }

    /// The priority the test's own process runs at, which is what a check's
    /// child inherits before it asks for its own.
    fn own_priority() -> i32 {
        #[cfg(unix)]
        {
            unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) }
        }
        #[cfg(not(unix))]
        {
            0
        }
    }

    /// The priority a command reports for itself when it starts `nice_by` lower
    /// than its parent, or exactly as its parent did, and then runs the same
    /// way [`CheckRunner::execute`] runs a check when `lower` is set: through
    /// [`lower_priority`] and the shared runner. The niced start stands in for a
    /// Panoptes that already runs at a lower priority than a check asks for.
    ///
    /// `/bin/ps` is named outright so the answer is the system's own reading and
    /// not whatever a `PATH` entry shadows `ps` with.
    #[cfg(unix)]
    fn started_priority(nice_by: i32, lower: bool) -> i32 {
        use std::os::unix::process::CommandExt;

        let mut command = Command::new("sh");
        command.arg("-c").arg("/bin/ps -o nice= -p $$");
        if nice_by != 0 {
            // SAFETY: as in `lower_priority`, the child makes one
            // async-signal-safe call before it execs the command.
            unsafe {
                command.pre_exec(move || {
                    libc::nice(nice_by);
                    Ok(())
                });
            }
        }
        if lower {
            lower_priority(&mut command);
        }
        let captured = capture_within(&mut command, TIMEOUT, Vec::new(), Vec::new())
            .expect("the command started")
            .expect("the command finished");
        String::from_utf8_lossy(&captured.stdout)
            .lines()
            .find_map(|line| line.trim().parse().ok())
            .expect("the command reported its priority")
    }

    #[test]
    fn a_passing_tree_holds_and_a_failing_tree_is_false() {
        let f = Fixture::new();
        let runner = runner(&f);

        let passing =
            check(&runner, &f.project, f.tree("passing")).expect("the Makefile answers the claim");
        assert_eq!(passing.outcome, CheckOutcome::Held);
        assert_eq!(
            passing.check.as_ref().map(|check| check.command.as_str()),
            Some("make test")
        );
        assert!(
            passing.output.iter().any(|line| line == "all tests pass"),
            "{:?}",
            passing.output
        );

        let failing =
            check(&runner, &f.project, f.tree("failing")).expect("the Makefile answers the claim");
        assert_eq!(failing.outcome, CheckOutcome::False);
        assert!(
            failing
                .output
                .iter()
                .any(|line| line.contains("failing tests")),
            "{:?}",
            failing.output
        );
    }

    #[test]
    fn a_tree_that_defines_no_command_stays_unchecked() {
        let f = Fixture::new();
        let runner = runner(&f);
        // The checkout defines a test target that the turn's tree does not
        // hold, so only a check that read the checkout could find it.
        std::fs::write(
            f.repo.join("Makefile"),
            "test:\n\t@echo from the checkout\n",
        )
        .expect("Makefile written");

        assert_eq!(check(&runner, &f.project, f.tree("no-command")), None);
    }

    #[test]
    fn a_check_runs_in_its_own_folder_named_for_the_lane_turn_and_project() {
        let f = Fixture::new();
        let result = check(&runner(&f), &f.project, f.tree("prints-path"))
            .expect("the Makefile answers the claim");
        assert_eq!(result.outcome, CheckOutcome::Held);
        let expected = f.checks.join("fix-login-4-7");
        assert!(
            result
                .output
                .iter()
                .any(|line| Path::new(line) == expected.as_path()),
            "{:?} should hold {}",
            result.output,
            expected.display()
        );
    }

    #[test]
    fn the_check_tree_is_gone_when_the_check_ends() {
        let f = Fixture::new();
        let runner = runner(&f);
        assert!(!f.checks.exists(), "the folder is made for a check");
        for tree in ["passing", "failing", "no-command"] {
            check(&runner, &f.project, f.tree(tree));
            assert!(
                !f.checks.join("fix-login-4-7").exists(),
                "{tree} left its tree behind"
            );
            assert_eq!(
                std::fs::read_dir(&f.checks)
                    .expect("checks folder read")
                    .count(),
                0
            );
        }
    }

    #[test]
    fn a_tree_the_repository_does_not_hold_is_unavailable() {
        let f = Fixture::new();
        let result = check(
            &runner(&f),
            &f.project,
            // A well-formed object id no commit of this repository holds.
            "0123456789012345678901234567890123456789",
        )
        .expect("a claim is answered one way or another");
        assert_eq!(
            result.outcome,
            CheckOutcome::Unavailable(Unavailable::CouldNotRun)
        );
        assert!(result.check.is_none());
        assert!(!f.checks.join("fix-login-4-7").exists());
    }

    #[test]
    fn a_check_leaves_the_users_checkout_index_and_head_alone() {
        let f = Fixture::new();
        let runner = runner(&f);
        let before = repo_state(&f.repo);
        for tree in ["passing", "failing", "no-command"] {
            check(&runner, &f.project, f.tree(tree));
        }
        assert_eq!(repo_state(&f.repo), before);
    }

    #[test]
    fn a_check_that_times_out_is_unavailable() {
        let f = Fixture::new();
        let runner = CheckRunner::with_timeout(f.checks.clone(), Duration::from_millis(300));
        let started = std::time::Instant::now();
        let result =
            check(&runner, &f.project, f.tree("slow")).expect("the Makefile answers the claim");
        assert_eq!(
            result.outcome,
            CheckOutcome::Unavailable(Unavailable::TimedOut)
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the deadline did not stop the command"
        );
        assert!(!f.checks.join("fix-login-4-7").exists());
    }

    #[test]
    fn a_missing_dependency_is_unavailable_never_false() {
        let f = Fixture::new();
        let result = check(&runner(&f), &f.project, f.tree("missing-deps"))
            .expect("the Makefile answers the claim");
        assert_eq!(
            result.outcome,
            CheckOutcome::Unavailable(Unavailable::DependenciesMissing)
        );
        assert_eq!(
            Unavailable::DependenciesMissing.reason(),
            "dependencies not installed"
        );
    }

    /// Whether a failed command's output says something it needs is missing,
    /// read through the same tail a check keeps.
    fn dependencies_missing(code: Option<i32>, text: &str) -> bool {
        let mut stream = OutputTail::new();
        stream.write(text.as_bytes());
        stream.missing_dependency(code)
    }

    #[test]
    fn the_missing_dependency_markers_are_the_shapes_a_missing_tool_prints() {
        let cases: [(Option<i32>, &str, bool); 9] = [
            (Some(127), "sh: 1: vitest: not found\n", true),
            (Some(127), "sh: vitest: command not found\n", true),
            (Some(1), "Error: Cannot find module 'vitest'\n", true),
            (Some(1), "Error: MODULE_NOT_FOUND\n", true),
            (
                Some(1),
                "ModuleNotFoundError: No module named 'pytest'\n",
                true,
            ),
            (
                Some(1),
                "no required module provides package example.com/app\n",
                true,
            ),
            (Some(1), "expected value not found in the output\n", false),
            (
                Some(2),
                "make: vitest: No such file or directory\nmake: *** [test] Error 1\n",
                true,
            ),
            (
                Some(2),
                "main.c:3:10: fatal error: foo.h: No such file or directory\n",
                false,
            ),
        ];
        for (code, text, expected) in cases {
            assert_eq!(
                dependencies_missing(code, text),
                expected,
                "{code:?} {text:?}"
            );
        }
    }

    #[test]
    fn a_check_runs_at_a_low_priority() {
        let f = Fixture::new();
        let result = check(&runner(&f), &f.project, f.tree("priority"))
            .expect("the Makefile answers the claim");
        assert_eq!(
            result.outcome,
            CheckOutcome::Held,
            "Panoptes runs at {}: {:?}",
            own_priority(),
            result.output
        );
        let niceness: i32 = result
            .output
            .iter()
            .find_map(|line| line.trim().parse().ok())
            .expect("the command reported its priority");
        assert!(
            niceness >= NICENESS,
            "the check ran at {niceness}, not below {NICENESS}; Panoptes runs at {}: {:?}",
            own_priority(),
            result.output
        );
    }

    #[test]
    fn a_checks_priority_is_the_lower_of_its_own_and_the_one_it_inherited() {
        assert_eq!(check_priority(0), NICENESS);
        assert_eq!(check_priority(NICENESS), NICENESS);
        assert_eq!(check_priority(NICENESS + 7), NICENESS + 7);
        // A process that inherited a higher priority than a check asks for,
        // which is what left a check running at 0 in CI.
        assert_eq!(check_priority(-NICENESS), NICENESS);
    }

    #[test]
    #[cfg(unix)]
    fn a_check_does_not_add_to_the_priority_it_inherits() {
        // A Panoptes that already runs lower starts its checks at that priority
        // or at `NICENESS`, whichever is lower, and never at the sum of the two.
        let inherited = started_priority(12, false);
        assert_eq!(
            started_priority(12, true),
            inherited.max(NICENESS),
            "the check added its priority to the {inherited} it inherited"
        );
    }

    #[test]
    fn a_result_keeps_only_the_last_two_hundred_lines() {
        let f = Fixture::new();
        let result = check(&runner(&f), &f.project, f.tree("many-lines"))
            .expect("the Makefile answers the claim");
        assert_eq!(result.outcome, CheckOutcome::Held);
        assert_eq!(result.output.len(), OUTPUT_LINES);
        assert_eq!(result.output.first().map(String::as_str), Some("line 51"));
        assert_eq!(result.output.last().map(String::as_str), Some("line 250"));
    }

    #[test]
    fn a_checks_local_files_are_the_projects_copied_files() {
        let f = Fixture::new();
        let runner = runner(&f);
        let with_copy = check(&runner, &f.project, f.tree("copy-files"))
            .expect("the Makefile answers the claim");
        assert_eq!(with_copy.outcome, CheckOutcome::Held);

        let bare = f.bare_project();
        let without_copy =
            check(&runner, &bare, f.tree("copy-files")).expect("the Makefile answers the claim");
        assert_eq!(without_copy.outcome, CheckOutcome::False);
    }

    #[test]
    fn a_second_check_of_the_same_turn_replaces_the_first_folder() {
        let f = Fixture::new();
        let runner = runner(&f);
        let leftover = f.checks.join("fix-login-4-7");
        std::fs::create_dir_all(&leftover).expect("leftover folder created");
        std::fs::write(leftover.join("stale.txt"), "stale\n").expect("leftover file written");

        let result =
            check(&runner, &f.project, f.tree("passing")).expect("the Makefile answers the claim");
        assert_eq!(result.outcome, CheckOutcome::Held);
        assert!(!leftover.join("stale.txt").exists());
    }

    #[test]
    fn a_disk_tree_reads_files_and_finds_names_inside_the_tree_only() {
        let dir = tempfile::tempdir().expect("temporary folder created");
        let root = dir.path();
        std::fs::create_dir_all(root.join("packages/api")).expect("package folder created");
        std::fs::create_dir_all(root.join(".git")).expect("git folder created");
        std::fs::write(root.join("Makefile"), "test:\n\t@true\n").expect("Makefile written");
        std::fs::write(root.join("packages/api/package.json"), "{}").expect("manifest written");
        std::fs::write(root.join(".git/config"), "kept").expect("git config written");
        std::os::unix::fs::symlink(root, root.join("loop")).expect("link created");

        let tree = DiskTree::new(root);
        assert_eq!(tree.read("Makefile").as_deref(), Some("test:\n\t@true\n"));
        assert_eq!(tree.read("missing"), None);
        assert_eq!(tree.read("packages"), None);
        assert_eq!(tree.paths_named("Makefile"), ["Makefile"]);
        assert_eq!(
            tree.paths_named("package.json"),
            ["packages/api/package.json"]
        );
        // Git's folder says nothing about the repository, and a link back to
        // the root is never followed.
        assert!(tree.paths_named("config").is_empty());
    }

    /// What a check must leave exactly as it found it: HEAD, the branch, the
    /// worktree status, the real index and every ref, plus the worktrees Git
    /// knows about.
    #[derive(Debug, PartialEq, Eq)]
    struct RepoState {
        head: String,
        branch: String,
        status: String,
        index: Vec<u8>,
        refs: String,
        worktrees: String,
    }

    fn repo_state(repo: &Path) -> RepoState {
        RepoState {
            head: git(repo, &["rev-parse", "HEAD"]),
            branch: git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]),
            status: git(repo, &["status", "--porcelain"]),
            index: std::fs::read(repo.join(".git/index")).expect("index read"),
            refs: git(repo, &["for-each-ref"]),
            worktrees: git(repo, &["worktree", "list", "--porcelain"]),
        }
    }

    #[test]
    fn a_folder_name_is_one_component_whatever_the_lane_name_is() {
        assert_eq!(folder_name("fix-login", 4, 7), "fix-login-4-7");
        assert_eq!(folder_name("../fix/login", 4, 7), "---fix-login-4-7");
        assert_eq!(folder_name("", 0, 1), "-0-1");
    }

    proptest! {
        #[test]
        fn a_folder_name_stays_inside_the_checks_folder(
            lane in ".{0,40}",
            turn in 0u32..10_000,
            project in 0i64..10_000,
        ) {
            let name = folder_name(&lane, turn, project);
            let folder = Path::new("/checks").join(&name);
            let suffix = format!("-{}-{}", turn, project);
            prop_assert_eq!(folder.components().count(), 3);
            prop_assert!(folder.starts_with("/checks"));
            prop_assert!(name.ends_with(&suffix));
            prop_assert!(name.is_ascii());
        }
    }

    #[test]
    fn a_results_lines_are_what_the_command_wrote_before_what_it_reported() {
        assert_eq!(
            kept_lines(vec!["out".into()], vec!["err".into()]),
            ["out", "err"]
        );

        let f = Fixture::new();
        let result = check(&runner(&f), &f.project, f.tree("both-streams"))
            .expect("the Makefile answers the claim");
        assert_eq!(result.outcome, CheckOutcome::Held);
        assert_eq!(result.output, ["out", "err"]);
    }

    #[test]
    fn a_result_keeps_a_bounded_part_of_a_line_too_long_to_keep() {
        let f = Fixture::new();
        let result = check(&runner(&f), &f.project, f.tree("long-line"))
            .expect("the Makefile answers the claim");
        assert_eq!(result.outcome, CheckOutcome::Held);
        assert_eq!(result.output.len(), 1, "{:?}", result.output);
        assert_eq!(result.output[0].len(), OUTPUT_LINE_BYTES);
    }

    #[test]
    fn the_output_a_stream_keeps_stays_bounded_while_it_arrives() {
        // A check that prints for an hour must cost what one that prints a page
        // costs, so the tail is cut as it arrives and not after the whole output
        // has been held.
        let mut stream = OutputTail::new();
        let line = "x".repeat(1024);
        let bound = OUTPUT_LINES * (OUTPUT_LINE_BYTES + 1);
        for _ in 0..4096 {
            stream.write(format!("{line}\n").as_bytes());
            let held = stream
                .lines
                .iter()
                .map(|line| line.len() + 1)
                .sum::<usize>()
                + stream.line.len()
                + stream.carried.len();
            assert!(held <= bound, "one stream held {held} bytes");
            assert!(stream.lines.len() <= OUTPUT_LINES);
        }
        let lines = stream.into_lines();
        assert_eq!(lines.len(), OUTPUT_LINES);
        assert_eq!(lines.last().map(String::as_str), Some(line.as_str()));
    }

    #[test]
    fn a_check_that_prints_more_than_a_page_still_finishes_and_keeps_its_tail() {
        let f = Fixture::new();
        let result = check(&runner(&f), &f.project, f.tree("floods"))
            .expect("the Makefile answers the claim");
        assert_eq!(result.outcome, CheckOutcome::Held);
        assert_eq!(result.output.len(), OUTPUT_LINES);
        assert_eq!(
            result.output.last().map(String::as_str),
            Some("line 20000 of a long run")
        );
    }

    #[test]
    fn a_sweep_removes_a_check_tree_an_earlier_run_left_behind() {
        let f = Fixture::new();
        let folder = f.checks.join("fix-login-4-7");
        // A run that was interrupted left its worktree behind: materialise one
        // the way a check does and walk away from it.
        std::fs::create_dir_all(&f.checks).expect("checks folder created");
        let commit = crate::git::trees::synthetic_commit(&f.repo, f.tree("passing"), &[])
            .expect("tree committed");
        git(
            &f.repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                &folder.to_string_lossy(),
                &commit,
            ],
        );
        assert!(folder.exists());
        assert!(git(&f.repo, &["worktree", "list", "--porcelain"]).contains("fix-login-4-7"));

        assert_eq!(
            sweep(&f.checks),
            Sweep {
                removed: 1,
                failures: Vec::new()
            }
        );
        assert!(!folder.exists());
        assert!(!git(&f.repo, &["worktree", "list", "--porcelain"]).contains("fix-login-4-7"));
    }

    /// Starts a thread that takes a slot and reports the moment it has it.
    fn waiter(
        limits: &std::sync::Arc<Limits>,
        repository: &str,
    ) -> (std::sync::mpsc::Receiver<()>, std::thread::JoinHandle<()>) {
        let (started, waiting) = std::sync::mpsc::channel();
        let limits = std::sync::Arc::clone(limits);
        let repository = repository.to_string();
        let handle = std::thread::spawn(move || {
            let _slot = limits.acquire(&repository);
            started.send(()).expect("the waiting check reports");
        });
        (waiting, handle)
    }

    #[test]
    fn a_second_check_of_one_repository_waits_for_the_first() {
        let limits = std::sync::Arc::new(Limits::new());
        let first = limits.acquire("repo");
        let (waiting, second) = waiter(&limits, "repo");

        assert!(
            waiting.recv_timeout(Duration::from_millis(150)).is_err(),
            "two checks of one repository ran together"
        );
        drop(first);
        waiting
            .recv_timeout(Duration::from_secs(5))
            .expect("the waiting check starts once the repository is free");
        second.join().expect("the waiting thread finished");
    }

    #[test]
    fn a_third_check_waits_while_two_are_running() {
        let limits = std::sync::Arc::new(Limits::new());
        let held = [limits.acquire("one"), limits.acquire("two")];
        let (waiting, third) = waiter(&limits, "three");

        assert!(
            waiting.recv_timeout(Duration::from_millis(150)).is_err(),
            "three checks ran at once"
        );
        drop(held);
        waiting
            .recv_timeout(Duration::from_secs(5))
            .expect("the waiting check starts once one finishes");
        third.join().expect("the waiting thread finished");
    }

    #[test]
    fn two_checks_of_one_repository_run_one_after_the_other() {
        let f = std::sync::Arc::new(Fixture::new());
        let runner = runner(&f);
        let mut checks = Vec::new();
        for turn in [4, 5] {
            let f = std::sync::Arc::clone(&f);
            let runner = runner.clone();
            checks.push(std::thread::spawn(move || {
                runner
                    .run(
                        &CheckTarget {
                            lane: "fix-login",
                            turn,
                            project: &f.project,
                            tree: f.tree("guard"),
                        },
                        &CheckRequest::new(CheckKind::Tests, None),
                    )
                    .expect("the Makefile answers the claim")
                    .outcome
            }));
        }
        for check in checks {
            assert_eq!(
                check.join().expect("the check thread finished"),
                CheckOutcome::Held,
                "the two checks of one repository ran together"
            );
        }
        assert!(!f.guard.exists());
    }

    #[test]
    fn a_sweep_of_a_folder_that_never_held_a_check_does_nothing() {
        let dir = tempfile::tempdir().expect("temporary folder created");
        assert_eq!(sweep(&dir.path().join("absent")), Sweep::default());
        assert_eq!(sweep(dir.path()), Sweep::default());
    }

    #[test]
    fn a_sweep_deletes_a_tree_whose_repository_link_is_gone() {
        let dir = tempfile::tempdir().expect("temporary folder created");
        let folder = dir.path().join("fix-login-4-7");
        std::fs::create_dir_all(&folder).expect("folder created");
        std::fs::write(folder.join("stale.txt"), "stale\n").expect("file written");
        assert_eq!(
            sweep(dir.path()),
            Sweep {
                removed: 1,
                failures: Vec::new()
            }
        );
        assert!(!folder.exists());
    }
}
