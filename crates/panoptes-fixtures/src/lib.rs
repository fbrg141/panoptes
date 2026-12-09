//! Test fixtures shared by every crate's tests: the fixture repositories in
//! `fixtures/repos` and a fake home folder built from `fixtures/home.json`.
//! Only ever a dev-dependency; this is the one place outside the project
//! store that writes files.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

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

/// What the fixture home holds, from `fixtures/home.json`. Paths are
/// written with `~` for the home folder; resolve them with
/// [`FixtureHome::path`].
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    /// The folders made in the home.
    pub folders: Vec<Folder>,
    /// Directories made inside some folders; a trailing `*` marks a
    /// repository.
    pub dirs: BTreeMap<String, Vec<String>>,
    /// Fixture repositories copied into the home, by target folder.
    pub repos: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Folder {
    pub path: String,
    /// Whether the folder gets a `.git` directory.
    pub git: bool,
}

pub fn manifest() -> Manifest {
    let text = fs::read_to_string(fixtures_dir().join("home.json")).expect("fixtures/home.json");
    serde_json::from_str(&text).expect("the fixture manifest parses")
}

/// A fresh home folder on disk built from the fixtures: each manifest
/// folder (with `.git` for repositories), the tree directories, and the
/// panoptes fixture repository copied into `~/code/personal/panoptes`.
///
/// It lives under `target/fixture-homes`, so its paths look like a real
/// home's rather than a temp folder's. Removed on drop.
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

    fn build(&self) {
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
    fn the_fixture_home_holds_every_folder_and_repository() {
        let home = FixtureHome::new();
        assert_eq!(home.manifest().folders.len(), 26);
        for folder in &home.manifest().folders {
            let path = home.path(&folder.path);
            assert!(path.is_dir(), "{}", path.display());
            assert_eq!(path.join(".git").is_dir(), folder.git, "{}", folder.path);
        }
        let panoptes = home.path("~/code/personal/panoptes");
        assert!(panoptes.join("scripts/check.sh").is_file());
        assert!(home.path("~/code/brenock/brenock.admin/.git").is_dir());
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
