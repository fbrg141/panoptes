//! The folders Pi uses: its config folder and where it keeps sessions.

use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Pi's config folder, `~/.pi/agent` unless overridden.
pub fn agent_dir() -> PathBuf {
    std::env::var_os("PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".pi/agent"))
}

/// Where Pi stores sessions: `$PI_CODING_AGENT_SESSION_DIR`, else the
/// `sessionDir` in Pi's global settings, else `<agent dir>/sessions`.
///
/// A relative `sessionDir` resolves against each session's working folder,
/// so there is no single folder to list; it falls back to the default.
pub fn sessions_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PI_CODING_AGENT_SESSION_DIR") {
        return PathBuf::from(dir);
    }
    let agent_dir = agent_dir();
    configured_sessions_dir(&agent_dir.join("settings.json"), &home())
        .unwrap_or_else(|| agent_dir.join("sessions"))
}

fn configured_sessions_dir(settings: &Path, home: &Path) -> Option<PathBuf> {
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(settings).ok()?).ok()?;
    let dir = settings["sessionDir"].as_str()?;
    if let Some(rest) = dir.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    let dir = PathBuf::from(dir);
    dir.is_absolute().then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(contents: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, contents).unwrap();
        (dir, path)
    }

    #[test]
    fn reads_absolute_and_home_relative_session_dirs() {
        let home = Path::new("/Users/me");
        let (_dir, path) = settings(r#"{"sessionDir": "/data/pi"}"#);
        assert_eq!(
            configured_sessions_dir(&path, home),
            Some("/data/pi".into())
        );
        let (_dir, path) = settings(r#"{"sessionDir": "~/pi-sessions"}"#);
        assert_eq!(
            configured_sessions_dir(&path, home),
            Some("/Users/me/pi-sessions".into())
        );
    }

    #[test]
    fn ignores_relative_or_missing_session_dirs() {
        let home = Path::new("/Users/me");
        let (_dir, path) = settings(r#"{"sessionDir": ".pi/sessions"}"#);
        assert_eq!(configured_sessions_dir(&path, home), None);
        let (_dir, path) = settings(r#"{"theme": "dark"}"#);
        assert_eq!(configured_sessions_dir(&path, home), None);
        assert_eq!(
            configured_sessions_dir(Path::new("/nonexistent"), home),
            None
        );
    }
}
