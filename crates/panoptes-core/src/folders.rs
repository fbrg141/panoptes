//! The folder index: every folder a Pi session ever started in, newest
//! first. Worktrees and temp paths are left out; see the folder index rule
//! in docs/swarm-plan.md.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{KnownFolder, SessionInfo};

/// Folders whose sessions are throwaway runs, never shown in the index.
const TEMP_ROOTS: [&str; 4] = [
    "/tmp",
    "/private/tmp",
    "/var/folders",
    "/private/var/folders",
];

/// One entry per distinct session `cwd`, with its session count and newest
/// `updated_at`, newest first and then by path. Reads the disk to tell git
/// repositories and worktrees apart, and never writes.
pub fn index(sessions: &[SessionInfo]) -> Vec<KnownFolder> {
    let mut by_cwd: BTreeMap<&Path, (u32, i64)> = BTreeMap::new();
    for session in sessions {
        let entry = by_cwd.entry(&session.cwd).or_insert((0, i64::MIN));
        entry.0 += 1;
        entry.1 = entry.1.max(session.updated_at);
    }
    let mut folders: Vec<KnownFolder> = by_cwd
        .into_iter()
        .filter(|(path, _)| !is_temp(path) && !is_worktree(path))
        .map(|(path, (session_count, last_active))| KnownFolder {
            path: path.to_path_buf(),
            session_count,
            last_active,
            is_git: path.join(".git").exists(),
        })
        .collect();
    folders.sort_by(|a, b| {
        b.last_active
            .cmp(&a.last_active)
            .then_with(|| a.path.cmp(&b.path))
    });
    folders
}

/// Whether `path` is under one of the system temp folders.
fn is_temp(path: &Path) -> bool {
    TEMP_ROOTS.iter().any(|root| path.starts_with(root))
}

/// Whether `path` is a git worktree: its `.git` is a file whose `gitdir:`
/// points into a `worktrees/` folder.
fn is_worktree(path: &Path) -> bool {
    let git = path.join(".git");
    if !git.is_file() {
        return false;
    }
    let Ok(text) = fs::read_to_string(&git) else {
        return false;
    };
    text.lines()
        .find_map(|line| line.strip_prefix("gitdir:"))
        .map(|gitdir| PathBuf::from(gitdir.trim()))
        .and_then(|gitdir| gitdir.parent().map(Path::to_path_buf))
        .is_some_and(|parent| parent.file_name().is_some_and(|name| name == "worktrees"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SessionState;
    use panoptes_harness::fixtures::FixtureHome;
    use std::time::UNIX_EPOCH;

    fn session(cwd: &str, updated_at: i64) -> SessionInfo {
        SessionInfo {
            id: format!("{cwd}-{updated_at}"),
            cwd: PathBuf::from(cwd),
            title: String::new(),
            prompt_count: 0,
            updated_at,
            state: SessionState::Idle,
        }
    }

    fn paths(folders: &[KnownFolder]) -> Vec<&Path> {
        folders.iter().map(|f| f.path.as_path()).collect()
    }

    /// Every session in the fixture home, read the way a harness would: the
    /// header line's `cwd` and the file's mtime.
    fn fixture_sessions(home: &FixtureHome) -> Vec<SessionInfo> {
        home.manifest()
            .session_files()
            .map(|(file, _)| {
                let path = home.sessions_dir().join(file);
                let text = fs::read_to_string(&path).unwrap();
                let header: serde_json::Value =
                    serde_json::from_str(text.lines().next().unwrap()).unwrap();
                let modified = fs::metadata(&path).unwrap().modified().unwrap();
                SessionInfo {
                    id: header["id"].as_str().unwrap().to_string(),
                    cwd: PathBuf::from(header["cwd"].as_str().unwrap()),
                    title: String::new(),
                    prompt_count: 0,
                    updated_at: modified.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64,
                    state: SessionState::Idle,
                }
            })
            .collect()
    }

    #[test]
    fn the_fixture_home_indexes_the_manifest_folders() {
        let home = FixtureHome::new();
        let expected: Vec<KnownFolder> = home
            .manifest()
            .folders
            .iter()
            .map(|f| KnownFolder {
                path: home.path(&f.path),
                session_count: f.sessions,
                last_active: f.last_active,
                is_git: f.git,
            })
            .collect();
        let sessions = fixture_sessions(&home);
        let folders = index(&sessions);
        assert_eq!(folders.len(), 26);
        assert_eq!(folders, expected);
        for excluded in &home.manifest().excluded {
            let path = home.path(excluded);
            assert!(sessions.iter().any(|s| s.cwd == path), "{excluded}");
            assert!(!paths(&folders).contains(&path.as_path()), "{excluded}");
        }
    }

    #[test]
    fn sessions_in_one_folder_are_counted_with_the_newest_time() {
        let folders = index(&[
            session("/work/a", 5),
            session("/work/a", 9),
            session("/work/a", 7),
        ]);
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].session_count, 3);
        assert_eq!(folders[0].last_active, 9);
        assert!(!folders[0].is_git);
    }

    #[test]
    fn folders_are_newest_first_then_by_path() {
        let folders = index(&[
            session("/work/old", 1),
            session("/work/b", 5),
            session("/work/a", 5),
            session("/work/new", 8),
        ]);
        let expected: Vec<&Path> = ["/work/new", "/work/a", "/work/b", "/work/old"]
            .iter()
            .map(Path::new)
            .collect();
        assert_eq!(paths(&folders), expected);
    }

    #[test]
    fn temp_paths_are_left_out() {
        let folders = index(&[
            session("/tmp/run", 1),
            session("/private/tmp", 1),
            session("/var/folders/xy/T/run", 1),
            session("/private/var/folders/xy/T/run", 1),
            session("/tmpfiles/kept", 1),
            session("/var/foldersx", 1),
        ]);
        let expected: Vec<&Path> = ["/tmpfiles/kept", "/var/foldersx"]
            .iter()
            .map(Path::new)
            .collect();
        assert_eq!(paths(&folders), expected);
    }

    #[test]
    fn only_a_git_file_pointing_into_worktrees_is_a_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let worktree = dir.path().join("worktree");
        fs::create_dir_all(&worktree).unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", repo.join(".git/worktrees/w").display()),
        )
        .unwrap();
        let submodule = dir.path().join("submodule");
        fs::create_dir_all(&submodule).unwrap();
        fs::write(submodule.join(".git"), "gitdir: ../repo/.git/modules/sub\n").unwrap();
        let plain = dir.path().join("plain");
        fs::create_dir_all(&plain).unwrap();

        assert!(is_worktree(&worktree));
        assert!(!is_worktree(&repo));
        assert!(!is_worktree(&submodule));
        assert!(!is_worktree(&plain));
    }
}
