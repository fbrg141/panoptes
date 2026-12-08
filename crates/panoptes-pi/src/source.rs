//! Pi as a session source: every session in Pi's session folder, with its
//! state worked out from how recently its file changed.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use panoptes_harness::{SessionInfo, SessionSource, SessionState};

use crate::sessions::{SessionCache, SessionSummary, millis};

/// A session whose file changed this recently is running.
const RUNNING_WINDOW: Duration = Duration::from_secs(20);

/// Reads Pi's sessions from one session folder, caching unchanged files.
pub struct PiSource {
    sessions_dir: PathBuf,
    cache: SessionCache,
}

impl PiSource {
    /// A source over the given session folder.
    pub fn new(sessions_dir: PathBuf) -> Self {
        Self {
            sessions_dir,
            cache: SessionCache::default(),
        }
    }

    /// A source over the folder Pi itself uses.
    pub fn from_pi() -> Self {
        Self::new(crate::sessions_dir())
    }

    /// How many session files this source has read so far.
    pub fn reads(&self) -> u64 {
        self.cache.reads()
    }
}

impl SessionSource for PiSource {
    fn scan(&mut self) -> Vec<SessionInfo> {
        let now = millis(SystemTime::now());
        self.cache
            .scan(&self.sessions_dir)
            .into_iter()
            .map(|summary| info(summary, now))
            .collect()
    }
}

/// The app's view of a session at `now` (Unix milliseconds).
fn info(summary: SessionSummary, now: i64) -> SessionInfo {
    let running = now - summary.updated_at < RUNNING_WINDOW.as_millis() as i64;
    SessionInfo {
        id: summary.id,
        cwd: summary.cwd,
        title: summary.title,
        prompt_count: summary.prompt_count,
        updated_at: summary.updated_at,
        state: if running {
            SessionState::Running
        } else {
            SessionState::Idle
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_harness::fixtures::FixtureHome;

    #[test]
    fn lists_every_fixture_session_with_the_recent_ones_matching() {
        let home = FixtureHome::new();
        let sessions = PiSource::new(home.sessions_dir()).scan();
        assert_eq!(sessions.len(), home.manifest().session_files().count());
        for recent in &home.manifest().recent {
            let session = sessions
                .iter()
                .find(|session| session.id == recent.id)
                .unwrap_or_else(|| panic!("no session {}", recent.id));
            assert_eq!(session.title, recent.title);
            assert_eq!(session.prompt_count, recent.prompts);
            assert_eq!(session.cwd, home.path(&recent.cwd));
            assert_eq!(session.updated_at, recent.last_active);
        }
        assert!(sessions.iter().all(|s| s.state == SessionState::Idle));
    }

    #[test]
    fn a_touched_session_runs_and_only_it_is_read_again() {
        let home = FixtureHome::new();
        let mut source = PiSource::new(home.sessions_dir());
        let first = source.scan();
        let reads = source.reads();
        assert_eq!(reads, first.len() as u64);

        let id = &home.manifest().recent[0].id;
        home.touch(id);
        let second = source.scan();
        assert_eq!(source.reads(), reads + 1);
        assert_eq!(second.len(), first.len());
        for session in &second {
            let expected = if &session.id == id {
                SessionState::Running
            } else {
                SessionState::Idle
            };
            assert_eq!(session.state, expected, "{}", session.id);
        }
    }

    #[test]
    fn the_state_is_recomputed_for_cached_files() {
        let summary = SessionSummary {
            id: "s1".to_string(),
            cwd: PathBuf::from("/code/app"),
            title: "Fix".to_string(),
            prompt_count: 1,
            updated_at: 1_000_000,
        };
        assert_eq!(
            info(summary.clone(), 1_010_000).state,
            SessionState::Running
        );
        assert_eq!(info(summary, 1_020_000).state, SessionState::Idle);
    }

    #[test]
    fn a_missing_folder_lists_nothing() {
        let mut source = PiSource::new(PathBuf::from("/nonexistent/panoptes"));
        assert!(source.scan().is_empty());
    }
}
