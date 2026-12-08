//! Test fixtures shared by every crate: the fake Pi home in
//! `fixtures/pi-sessions` and the fixture repositories in `fixtures/repos`.
//! Only built with the `fixtures` feature, which crates enable for their
//! tests; this is the one place outside the project store that writes files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

/// The repository root.
pub fn workspace_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `fixtures/` at the repository root.
pub fn fixtures_dir() -> PathBuf {
    workspace_dir().join("fixtures")
}

/// A fixture repository: `panoptes`, `node-husky`, `python-precommit` or
/// `empty`. Read it in place; never write into it.
pub fn repo(name: &str) -> PathBuf {
    fixtures_dir().join("repos").join(name)
}

/// What the fake Pi home holds, from `fixtures/pi-sessions/manifest.json`.
/// Paths are written with `~` for the home folder; resolve them with
/// [`FixtureHome::path`].
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    /// The folders the folder index must return, newest first.
    pub folders: Vec<ExpectedFolder>,
    /// The prototype's eight recent sessions.
    pub recent: Vec<RecentSession>,
    /// Session ids the prototype shows as running.
    pub running_in_prototype: Vec<String>,
    /// Session folders the index must leave out.
    pub excluded: Vec<String>,
    mtimes: std::collections::BTreeMap<String, i64>,
    dirs: std::collections::BTreeMap<String, Vec<String>>,
    repos: std::collections::BTreeMap<String, String>,
    worktrees: Vec<Worktree>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExpectedFolder {
    pub path: String,
    pub sessions: u32,
    /// Unix milliseconds.
    pub last_active: i64,
    pub git: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RecentSession {
    pub id: String,
    pub cwd: String,
    pub title: String,
    pub prompts: u32,
    /// Unix milliseconds.
    pub last_active: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct Worktree {
    path: String,
    gitdir: String,
}

impl Manifest {
    /// Every session file, relative to the sessions folder, with its mtime.
    pub fn session_files(&self) -> impl Iterator<Item = (&str, i64)> {
        self.mtimes.iter().map(|(file, ms)| (file.as_str(), *ms))
    }
}

pub fn manifest() -> Manifest {
    let text = fs::read_to_string(fixtures_dir().join("pi-sessions/manifest.json"))
        .expect("fixtures/pi-sessions/manifest.json");
    serde_json::from_str(&text).expect("the fixture manifest parses")
}

/// A fresh home folder on disk built from the fixtures: the session folder
/// with `@HOME@` replaced by this home, every session file's mtime set from
/// the manifest, each indexed folder created (with `.git` for repositories),
/// the tree directories, the panoptes fixture repository copied into
/// `~/code/personal/panoptes`, and a worktree whose `.git` is a file.
///
/// It lives under `target/fixture-homes`, not the system temp folder, since
/// the folder index leaves temp paths out. Removed on drop.
pub struct FixtureHome {
    root: PathBuf,
    manifest: Manifest,
}

static NEXT: AtomicU32 = AtomicU32::new(0);

impl FixtureHome {
    pub fn new() -> Self {
        let manifest = manifest();
        let root = workspace_dir().join("target/fixture-homes").join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create the fixture home");
        let root = root.canonicalize().expect("canonical fixture home");
        let home = Self { root, manifest };
        home.build();
        home
    }

    /// The home folder, `~`.
    pub fn home(&self) -> &Path {
        &self.root
    }

    /// Pi's session folder inside this home.
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join(".pi/agent/sessions")
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// `~/x` resolved against this home; `~` is the home itself and absolute
    /// paths are returned as they are.
    pub fn path(&self, tilde: &str) -> PathBuf {
        match tilde.strip_prefix('~') {
            Some(rest) => self.root.join(rest.trim_start_matches('/')),
            None => PathBuf::from(tilde),
        }
    }

    /// The session file for `id`.
    pub fn session_file(&self, id: &str) -> PathBuf {
        let (file, _) = self
            .manifest
            .session_files()
            .find(|(file, _)| file.ends_with(&format!("_{id}.jsonl")))
            .unwrap_or_else(|| panic!("no fixture session {id}"));
        self.sessions_dir().join(file)
    }

    /// Marks a session as just changed by setting its mtime to now.
    pub fn touch(&self, id: &str) {
        set_mtime(&self.session_file(id), SystemTime::now());
    }

    fn build(&self) {
        let source = fixtures_dir().join("pi-sessions/sessions");
        let home = self.root.to_string_lossy().into_owned();
        for (file, ms) in self.manifest.session_files() {
            let text = fs::read_to_string(source.join(file)).expect("read a fixture session");
            let target = self.sessions_dir().join(file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(&target, text.replace("@HOME@", &home)).unwrap();
            set_mtime(&target, UNIX_EPOCH + Duration::from_millis(ms as u64));
        }
        for folder in &self.manifest.folders {
            let path = self.path(&folder.path);
            fs::create_dir_all(&path).unwrap();
            if folder.git {
                fs::create_dir_all(path.join(".git")).unwrap();
            }
        }
        for (parent, dirs) in &self.manifest.dirs {
            for dir in dirs {
                let (dir, git) = match dir.strip_suffix('*') {
                    Some(dir) => (dir, true),
                    None => (dir.as_str(), false),
                };
                let path = self.path(parent).join(dir);
                fs::create_dir_all(&path).unwrap();
                if git {
                    fs::create_dir_all(path.join(".git")).unwrap();
                }
            }
        }
        for (target, name) in &self.manifest.repos {
            copy_dir(&repo(name), &self.path(target));
        }
        for worktree in &self.manifest.worktrees {
            let path = self.path(&worktree.path);
            fs::create_dir_all(&path).unwrap();
            let gitdir = self.path(&worktree.gitdir);
            fs::create_dir_all(&gitdir).unwrap();
            fs::write(path.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        }
    }
}

impl Default for FixtureHome {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FixtureHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn set_mtime(path: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(time))
        .expect("set a fixture mtime");
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_home_holds_every_session_and_folder() {
        let home = FixtureHome::new();
        let manifest = home.manifest();
        assert_eq!(manifest.folders.len(), 26);
        assert_eq!(manifest.recent.len(), 8);
        let total: u32 = manifest.folders.iter().map(|f| f.sessions).sum();
        assert_eq!(
            manifest.session_files().count() as u32,
            total + manifest.excluded.len() as u32
        );
        for folder in &manifest.folders {
            let path = home.path(&folder.path);
            assert!(path.is_dir(), "{}", path.display());
            assert_eq!(path.join(".git").is_dir(), folder.git, "{}", folder.path);
        }
        let panoptes = home.path("~/code/personal/panoptes");
        assert!(panoptes.join("scripts/check.sh").is_file());
        assert!(home.path("~/Panoptes/lanes/panoptes/lane-1/.git").is_file());
        let file = home.session_file("01a255d6");
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains(&format!("\"cwd\":\"{}/code/brenock", home.home().display())));
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        assert_eq!(
            modified.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64,
            manifest.recent[0].last_active
        );
        home.touch("01a255d6");
        let touched = fs::metadata(&file).unwrap().modified().unwrap();
        assert!(SystemTime::now().duration_since(touched).unwrap() < Duration::from_secs(5));
    }

    #[test]
    fn a_dropped_home_is_removed() {
        let root = {
            let home = FixtureHome::new();
            home.home().to_path_buf()
        };
        assert!(!root.exists());
    }
}
