//! Finding the `claude` executable and the folder Claude Code keeps its
//! sessions in.
//!
//! An app launched from Finder gets a minimal `PATH`, so the user's shell
//! setup cannot be relied on: `$PANOPTES_CLAUDE` first, then the places an
//! install puts the program.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Context;

/// The Claude Code install the adapter drives, and the `PATH` to give its
/// process.
///
/// There is no version gate: Claude Code's stream protocol carries its own
/// version in the turn's `system/init` record, and the adapter reads only
/// record shapes a missing field cannot break. A version check would refuse
/// to start on a newer CLI for no gain.
#[derive(Debug, Clone)]
pub struct ClaudeInstall {
    pub program: PathBuf,
    pub path_env: OsString,
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The search path for `claude`: the inherited `PATH` plus the places npm,
/// Homebrew and the local installer put binaries.
fn search_path() -> OsString {
    let home = home();
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    for extra in [
        home.join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ] {
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// The first candidate that exists: the explicit override, then the search
/// path in order.
fn find(explicit: Option<PathBuf>, candidates: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    explicit
        .into_iter()
        .chain(candidates)
        .find(|candidate| candidate.is_file())
}

/// Finds `claude`, in order: `$PANOPTES_CLAUDE`, then the search path.
pub fn locate() -> anyhow::Result<ClaudeInstall> {
    let path_env = search_path();
    let program = find(
        std::env::var_os("PANOPTES_CLAUDE").map(PathBuf::from),
        std::env::split_paths(&path_env).map(|dir| dir.join("claude")),
    )
    .context("Could not find `claude`. Install Claude Code, or set PANOPTES_CLAUDE to its path.")?;
    Ok(ClaudeInstall { program, path_env })
}

/// Claude Code's config folder, `$CLAUDE_CONFIG_DIR` unless it is set.
pub fn config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".claude"))
}

/// Where Claude Code keeps sessions: `<config dir>/projects`.
pub fn projects_dir() -> PathBuf {
    config_dir().join("projects")
}

/// The folder Claude Code files one working directory's sessions under, and
/// the session file inside it.
///
/// The folder is the absolute working directory with every byte that is not
/// an ASCII letter or digit replaced by `-`, so `/Users/me/.work` becomes
/// `-Users-me--work`. Claude Code resolves symbolic links before naming the
/// folder (a session started in `/tmp/x` is filed under `-private-tmp-x`), so
/// this resolves them too.
pub fn project_dir(projects: &Path, cwd: &Path) -> PathBuf {
    projects.join(encode_dir(&resolved(cwd)))
}

/// The session file Claude Code writes for `id` in `cwd`.
pub fn session_file(projects: &Path, cwd: &Path, id: &str) -> PathBuf {
    project_dir(projects, cwd).join(format!("{id}.jsonl"))
}

/// `cwd` with symbolic links resolved, or unchanged when it cannot be
/// resolved (a deleted folder still has a file to read).
fn resolved(cwd: &Path) -> PathBuf {
    cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf())
}

/// The folder name Claude Code gives `path`, byte for byte.
pub fn encode_dir(path: &Path) -> String {
    path_bytes(path)
        .into_iter()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                char::from(byte)
            } else {
                '-'
            }
        })
        .collect()
}

fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        path.to_string_lossy().into_owned().into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "panoptes-claude-locate-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_working_directory_becomes_one_folder_name() {
        assert_eq!(encode_dir(Path::new("/Users/me/.work")), "-Users-me--work");
        assert_eq!(
            encode_dir(Path::new("/Users/example/work/demo")),
            "-Users-example-work-demo"
        );
        assert_eq!(encode_dir(Path::new("/private/tmp/x")), "-private-tmp-x");
        assert_eq!(encode_dir(Path::new("/")), "-");
        assert_eq!(encode_dir(Path::new("C:\\Users\\me")), "C--Users-me");
    }

    #[test]
    fn a_session_is_filed_under_its_resolved_working_directory() {
        let dir = scratch("resolve");
        let link = dir.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        #[cfg(not(unix))]
        std::fs::create_dir_all(&link).unwrap();
        let expected = encode_dir(&dir.canonicalize().unwrap());
        assert_eq!(
            project_dir(Path::new("/projects"), &link),
            Path::new("/projects").join(expected)
        );
        assert_eq!(
            session_file(Path::new("/projects"), &dir, "s1"),
            Path::new("/projects")
                .join(encode_dir(&dir.canonicalize().unwrap()))
                .join("s1.jsonl")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_override_wins_over_the_search_path() {
        let dir = scratch("find");
        let named = dir.join("claude");
        std::fs::write(&named, "#!/bin/sh\n").unwrap();
        let other = dir.join("other");
        std::fs::write(&other, "#!/bin/sh\n").unwrap();
        assert_eq!(
            find(Some(named.clone()), [other.clone()].into_iter()),
            Some(named)
        );
    }

    #[test]
    fn the_first_existing_candidate_is_used() {
        let dir = scratch("first");
        let second = dir.join("claude");
        std::fs::write(&second, "#!/bin/sh\n").unwrap();
        let missing = dir.join("missing");
        assert_eq!(
            find(None, [missing.clone(), second.clone()].into_iter()),
            Some(second)
        );
        assert_eq!(find(None, [missing].into_iter()), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_projects_folder_lives_in_the_config_folder() {
        assert_eq!(projects_dir(), config_dir().join("projects"));
        assert!(
            config_dir().ends_with(".claude") || std::env::var_os("CLAUDE_CONFIG_DIR").is_some()
        );
    }
}
