//! The project store: projects saved as JSON in the app support folder.
//!
//! This is the only non-test code in Panoptes that writes a file. Every
//! change is saved at once with an atomic write: a temporary file in the
//! same folder, then a rename over the store. A file that cannot be read is
//! moved aside to `<file>.bak` and the store starts empty, so the user's
//! data is never overwritten silently.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::model::{Project, ProjectId};

/// The file format version this build reads and writes.
const VERSION: u32 = 1;

/// The file's shape on disk: `{ "version": 1, "projects": [...] }`.
#[derive(Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    projects: Vec<Project>,
}

/// The saved projects, backed by one JSON file.
#[derive(Debug)]
pub struct ProjectStore {
    path: PathBuf,
    projects: Vec<Project>,
    /// Why saving is refused: set when the file could not be read and could
    /// not be moved aside, so a save would destroy it.
    blocked: Option<String>,
}

impl ProjectStore {
    /// Opens the store at `path`. A missing file gives an empty store; a
    /// corrupt one is renamed to `<file>.bak` and the store starts empty.
    pub fn open(path: PathBuf) -> ProjectStore {
        let (projects, blocked) = match load(&path) {
            Ok(projects) => (projects, None),
            Err(Unreadable::Corrupt) => match move_aside(&path) {
                Ok(_) => (Vec::new(), None),
                Err(err) => (Vec::new(), Some(format!("{err:#}"))),
            },
            Err(Unreadable::Io(err)) => (Vec::new(), Some(err)),
        };
        ProjectStore {
            path,
            projects,
            blocked,
        }
    }

    /// The file this store saves to.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Every project, in the order they were added.
    pub fn projects(&self) -> &[Project] {
        &self.projects
    }

    /// Adds and saves a project with the id `p<now_ms>`, made unique with a
    /// suffix when that id is taken.
    pub fn add(&mut self, name: &str, folders: Vec<PathBuf>, now_ms: i64) -> Result<Project> {
        let project = Project {
            id: self.unique_id(now_ms),
            name: clean_name(name)?,
            folders,
            created_at: now_ms,
        };
        let mut next = self.projects.clone();
        next.push(project.clone());
        self.commit(next)?;
        Ok(project)
    }

    /// Renames and saves the project with `id`.
    pub fn rename(&mut self, id: &ProjectId, name: &str) -> Result<()> {
        let name = clean_name(name)?;
        let mut next = self.projects.clone();
        let project = next
            .iter_mut()
            .find(|p| &p.id == id)
            .ok_or_else(|| unknown(id))?;
        project.name = name;
        self.commit(next)
    }

    /// Removes the project with `id` and saves.
    pub fn remove(&mut self, id: &ProjectId) -> Result<()> {
        let mut next = self.projects.clone();
        let before = next.len();
        next.retain(|p| &p.id != id);
        if next.len() == before {
            return Err(unknown(id));
        }
        self.commit(next)
    }

    /// `p<now_ms>`, or `p<now_ms>-2`, `-3`, ... when that is taken.
    fn unique_id(&self, now_ms: i64) -> ProjectId {
        let base = format!("p{now_ms}");
        let taken = |id: &str| self.projects.iter().any(|p| p.id.0 == id);
        let mut id = base.clone();
        let mut n = 2;
        while taken(&id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        ProjectId(id)
    }

    /// Saves `next` and only then makes it the store's state.
    fn commit(&mut self, next: Vec<Project>) -> Result<()> {
        if let Some(why) = &self.blocked {
            bail!(
                "the project store {} could not be read, so it is not overwritten: {why}",
                self.path.display()
            );
        }
        save(&self.path, &next)?;
        self.projects = next;
        Ok(())
    }
}

/// Where the projects live: `~/Library/Application Support/Panoptes/
/// projects.json`, or `.../Panoptes/dev/projects.json` in debug builds so
/// development never touches the real store.
pub fn default_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut dir = home.join("Library/Application Support/Panoptes");
    if cfg!(debug_assertions) {
        dir.push("dev");
    }
    dir.join("projects.json")
}

/// Why the store file could not be loaded.
enum Unreadable {
    /// The file exists but is not a store this build understands.
    Corrupt,
    /// The file could not be read at all.
    Io(String),
}

/// Reads the projects at `path`; a missing file is an empty store.
fn load(path: &Path) -> Result<Vec<Project>, Unreadable> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(Unreadable::Io(format!("{}: {err}", path.display()))),
    };
    match serde_json::from_slice::<StoreFile>(&bytes) {
        Ok(file) if file.version == VERSION => Ok(file.projects),
        _ => Err(Unreadable::Corrupt),
    }
}

/// Renames the corrupt file to `<file>.bak`, or `<file>.bak.2`, ... when an
/// older backup is already there, and returns the backup's path.
fn move_aside(path: &Path) -> Result<PathBuf> {
    let mut backup = with_suffix(path, ".bak");
    let mut n = 2;
    while backup.exists() {
        backup = with_suffix(path, &format!(".bak.{n}"));
        n += 1;
    }
    fs::rename(path, &backup)
        .with_context(|| format!("moving {} to {}", path.display(), backup.display()))?;
    Ok(backup)
}

/// Writes the projects atomically: a temporary file next to the store,
/// flushed to disk, then renamed over it. Creates the folder if needed.
fn save(path: &Path, projects: &[Project]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let file = StoreFile {
        version: VERSION,
        projects: projects.to_vec(),
    };
    let json = serde_json::to_vec_pretty(&file)?;
    let temp = with_suffix(path, ".tmp");
    let written = write_synced(&temp, &json).and_then(|()| {
        fs::rename(&temp, path).with_context(|| format!("replacing {}", path.display()))
    });
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// Writes `bytes` to a new file at `path` and flushes it to disk.
fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file =
        fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

/// `path` with `suffix` appended to its file name.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// The trimmed name, refused when blank.
fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("a project needs a name");
    }
    Ok(name.to_string())
}

/// The error for an id no project has.
fn unknown(id: &ProjectId) -> anyhow::Error {
    anyhow!("no project has the id {}", id.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &tempfile::TempDir) -> ProjectStore {
        ProjectStore::open(dir.path().join("projects.json"))
    }

    fn folders() -> Vec<PathBuf> {
        vec![PathBuf::from("/work/panoptes"), PathBuf::from("/work/site")]
    }

    #[test]
    fn a_missing_file_is_an_empty_store() {
        let dir = tempfile::tempdir().unwrap();
        assert!(store_in(&dir).projects().is_empty());
        assert!(!dir.path().join("projects.json").exists());
    }

    #[test]
    fn projects_survive_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        let first = store.add("panoptes", folders(), 1_000).unwrap();
        let second = store.add("site", vec![], 2_000).unwrap();
        let reopened = store_in(&dir);
        assert_eq!(reopened.projects(), &[first, second]);
    }

    #[test]
    fn the_file_is_versioned_json() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        store.add("panoptes", folders(), 1_000).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["projects"][0]["name"], "panoptes");
    }

    #[test]
    fn add_returns_the_saved_project() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        let project = store.add("  panoptes ", folders(), 1_000).unwrap();
        assert_eq!(project.id, ProjectId("p1000".into()));
        assert_eq!(project.name, "panoptes");
        assert_eq!(project.folders, folders());
        assert_eq!(project.created_at, 1_000);
        assert_eq!(store.projects(), std::slice::from_ref(&project));
    }

    #[test]
    fn ids_are_unique_within_one_millisecond() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        let ids: Vec<String> = (0..3)
            .map(|_| store.add("p", vec![], 5).unwrap().id.0)
            .collect();
        assert_eq!(ids, ["p5", "p5-2", "p5-3"]);
    }

    #[test]
    fn rename_changes_and_saves_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        let project = store.add("panoptes", folders(), 1_000).unwrap();
        store.rename(&project.id, "watchroom").unwrap();
        assert_eq!(store.projects()[0].name, "watchroom");
        assert_eq!(store_in(&dir).projects()[0].name, "watchroom");
    }

    #[test]
    fn remove_drops_and_saves() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        let gone = store.add("panoptes", folders(), 1_000).unwrap();
        let kept = store.add("site", vec![], 2_000).unwrap();
        store.remove(&gone.id).unwrap();
        assert_eq!(store.projects(), std::slice::from_ref(&kept));
        assert_eq!(store_in(&dir).projects(), &[kept]);
    }

    #[test]
    fn unknown_ids_and_blank_names_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        let project = store.add("panoptes", vec![], 1_000).unwrap();
        let missing = ProjectId("p9".into());
        assert!(store.rename(&missing, "x").is_err());
        assert!(store.remove(&missing).is_err());
        assert!(store.rename(&project.id, "  ").is_err());
        assert!(store.add("", vec![], 2_000).is_err());
        assert_eq!(store_in(&dir).projects(), &[project]);
    }

    #[test]
    fn the_atomic_write_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store_in(&dir);
        let project = store.add("panoptes", folders(), 1_000).unwrap();
        store.rename(&project.id, "watchroom").unwrap();
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["projects.json"]);
    }

    #[test]
    fn a_corrupt_file_is_kept_as_bak_and_the_store_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        fs::write(&path, "{ not json").unwrap();
        let mut store = ProjectStore::open(path.clone());
        assert!(store.projects().is_empty());
        let backup = dir.path().join("projects.json.bak");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{ not json");
        assert!(!path.exists());

        store.add("panoptes", vec![], 1_000).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{ not json");
        assert_eq!(store_in(&dir).projects().len(), 1);
    }

    #[test]
    fn an_older_backup_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        fs::write(dir.path().join("projects.json.bak"), "first").unwrap();
        fs::write(&path, r#"{ "version": 99, "projects": [] }"#).unwrap();
        assert!(ProjectStore::open(path).projects().is_empty());
        let first = dir.path().join("projects.json.bak");
        let second = dir.path().join("projects.json.bak.2");
        assert_eq!(fs::read_to_string(first).unwrap(), "first");
        assert!(fs::read_to_string(second).unwrap().contains("99"));
    }

    #[test]
    fn an_unreadable_store_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        fs::create_dir(&path).unwrap();
        let mut store = ProjectStore::open(path.clone());
        assert!(store.projects().is_empty());
        assert!(store.add("panoptes", vec![], 1_000).is_err());
        assert!(store.projects().is_empty());
        assert!(path.is_dir());
    }

    #[test]
    fn the_first_save_creates_missing_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Panoptes/dev/projects.json");
        let mut store = ProjectStore::open(path.clone());
        let project = store.add("panoptes", folders(), 1_000).unwrap();
        assert_eq!(ProjectStore::open(path).projects(), &[project]);
    }

    #[test]
    fn the_default_path_is_in_application_support() {
        let path = default_path();
        let folder = if cfg!(debug_assertions) {
            "Library/Application Support/Panoptes/dev/projects.json"
        } else {
            "Library/Application Support/Panoptes/projects.json"
        };
        assert!(path.ends_with(folder), "{}", path.display());
    }
}
