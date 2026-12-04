//! Listing Claude Code's sessions by reading its project folder.
//!
//! Claude Code's stream has no command that lists sessions, so this reads the
//! folder it writes instead: `<projects>/<encoded cwd>/<session id>.jsonl`,
//! one JSON object per line, appended as the conversation grows. Results are
//! cached per file by size and modification time, so only changed sessions are
//! read again.
//!
//! A session file holds far more than the conversation — prompt snapshots,
//! request bodies, cost state, subagent rows — so a line is only parsed when it
//! can be a conversation row, and unknown row types are ignored.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use panoptes_harness::{DiscoveredSession, HarnessRef};
use serde_json::Value;

use crate::map::{INTERRUPT_MARKER, iso_millis, text_of};

/// What one file said about its session, kept until the file changes.
#[derive(Default)]
pub struct SessionCache {
    entries: HashMap<PathBuf, (u64, SystemTime, DiscoveredSession)>,
}

fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl SessionCache {
    pub fn scan(&mut self, root: &Path) -> Vec<DiscoveredSession> {
        let mut seen = HashSet::new();
        let Ok(projects) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        for project in projects.flatten() {
            let Ok(files) = std::fs::read_dir(project.path()) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().is_none_or(|ext| ext != "jsonl") {
                    continue;
                }
                let Ok(meta) = file.metadata() else { continue };
                let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                let fresh = self
                    .entries
                    .get(&path)
                    .is_some_and(|(size, mtime, _)| *size == meta.len() && *mtime == modified);
                if !fresh {
                    match read_summary(&path, &meta) {
                        Some(summary) => {
                            self.entries
                                .insert(path.clone(), (meta.len(), modified, summary));
                        }
                        None => {
                            self.entries.remove(&path);
                            continue;
                        }
                    }
                }
                seen.insert(path);
            }
        }
        self.entries.retain(|path, _| seen.contains(path));
        self.entries
            .values()
            .map(|(_, _, summary)| summary.clone())
            .collect()
    }
}

fn read_summary(path: &Path, meta: &std::fs::Metadata) -> Option<DiscoveredSession> {
    let id = path.file_stem()?.to_str()?.to_string();
    let mut reader = BufReader::new(File::open(path).ok()?);
    let mut line = Vec::new();
    let mut cwd: Option<String> = None;
    let mut title: Option<String> = None;
    let mut created: Option<i64> = None;
    let mut prompts = 0u32;
    let mut replies: HashSet<String> = HashSet::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let conversation =
            contains(&line, b"\"type\":\"user\"") || contains(&line, b"\"type\":\"assistant\"");
        if !conversation {
            continue;
        }
        let Ok(row) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if row["isSidechain"].as_bool().unwrap_or(false) {
            continue;
        }
        match row["type"].as_str().unwrap_or_default() {
            "user" => {
                if cwd.is_none() {
                    cwd = row["cwd"].as_str().map(str::to_string);
                }
                if created.is_none() {
                    created = row["timestamp"].as_str().and_then(iso_millis);
                }
                let text = text_of(&row["message"]["content"]);
                // A tool result is an answer, not something the user wrote.
                if let Some(text) = text
                    && text.trim() != INTERRUPT_MARKER
                {
                    prompts += 1;
                    title.get_or_insert_with(|| first_line(&text));
                }
            }
            "assistant" => {
                if cwd.is_none() {
                    cwd = row["cwd"].as_str().map(str::to_string);
                }
                if created.is_none() {
                    created = row["timestamp"].as_str().and_then(iso_millis);
                }
                // One model message spans a row per content block.
                if let Some(id) = row["message"]["id"].as_str() {
                    replies.insert(id.to_string());
                } else if let Some(uuid) = row["uuid"].as_str() {
                    replies.insert(uuid.to_string());
                }
            }
            _ => {}
        }
    }
    if prompts == 0 && replies.is_empty() {
        return None;
    }
    let message_count = prompts + u32::try_from(replies.len()).unwrap_or(u32::MAX);
    Some(DiscoveredSession {
        harness_ref: HarnessRef {
            harness: "claude".to_string(),
            id,
            locator: path.to_string_lossy().into_owned(),
            cwd: cwd.unwrap_or_default(),
        },
        title: title.unwrap_or_else(|| "New session".to_string()),
        created_at: created.unwrap_or_else(|| millis(meta.created().unwrap_or(UNIX_EPOCH))),
        updated_at: millis(meta.modified().unwrap_or(UNIX_EPOCH)),
        message_count,
        // `--fork-session` is not part of the adapter yet, so no session names
        // a parent.
        parent_locator: None,
    })
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() > 120 {
        format!("{}…", line.chars().take(120).collect::<String>())
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded session file, written where Claude Code files it.
    fn write_session(root: &Path, name: &str, rows: &str) -> PathBuf {
        let dir = root.join("-Users-example-work-demo");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, rows).unwrap();
        path
    }

    fn recorded() -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/history.jsonl");
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn summarises_a_session_from_its_first_prompt() {
        let root =
            std::env::temp_dir().join(format!("panoptes-claude-sessions-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        write_session(
            &root,
            "00000000-0000-4000-8000-000000000022.jsonl",
            &recorded(),
        );
        let sessions = SessionCache::default().scan(&root);
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.harness_ref.harness, "claude");
        assert_eq!(
            session.harness_ref.id,
            "00000000-0000-4000-8000-000000000022"
        );
        assert_eq!(session.harness_ref.cwd, "/Users/example/work/demo");
        assert_eq!(
            session.title,
            "Read hello.txt in the current directory and reply with its exact contents, nothing else."
        );
        // Two prompts and three model messages: the two rows of one message
        // count once.
        assert_eq!(session.message_count, 5);
        assert_eq!(session.created_at, 1_767_225_600_030);
        assert!(session.harness_ref.locator.ends_with(".jsonl"));
        assert_eq!(session.parent_locator, None);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn skips_files_that_hold_no_conversation() {
        let root =
            std::env::temp_dir().join(format!("panoptes-claude-nosession-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        write_session(&root, "notes.txt", "hello\n");
        write_session(&root, "broken.jsonl", "not json\n");
        write_session(
            &root,
            "bookkeeping.jsonl",
            "{\"type\":\"attachment\",\"uuid\":\"a\"}\n{\"type\":\"last-prompt\",\"lastPrompt\":\"hi\"}\n",
        );
        assert!(SessionCache::default().scan(&root).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_subagent_row_names_no_title_and_counts_no_prompt() {
        let root =
            std::env::temp_dir().join(format!("panoptes-claude-sidechain-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        write_session(
            &root,
            "s1.jsonl",
            &[
                r#"{"type":"user","isSidechain":true,"uuid":"a","cwd":"/code","message":{"role":"user","content":[{"type":"text","text":"subagent prompt"}]}}"#,
                r#"{"type":"assistant","isSidechain":false,"uuid":"b","cwd":"/code","message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"hi"}]}}"#,
            ]
            .join("\n"),
        );
        let sessions = SessionCache::default().scan(&root);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "New session");
        assert_eq!(sessions[0].message_count, 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rescans_changed_files_and_forgets_deleted_ones() {
        let root =
            std::env::temp_dir().join(format!("panoptes-claude-rescan-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut cache = SessionCache::default();
        let path = write_session(
            &root,
            "s1.jsonl",
            r#"{"type":"user","uuid":"a","cwd":"/code","message":{"role":"user","content":"first"}}"#,
        );
        assert_eq!(cache.scan(&root)[0].title, "first");

        write_session(
            &root,
            "s1.jsonl",
            &[
                r#"{"type":"user","uuid":"a","cwd":"/code","message":{"role":"user","content":"first"}}"#,
                r#"{"type":"user","uuid":"b","cwd":"/code","message":{"role":"user","content":"second"}}"#,
            ]
            .join("\n"),
        );
        assert_eq!(cache.scan(&root)[0].message_count, 2);

        std::fs::remove_file(path).unwrap();
        assert!(cache.scan(&root).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_missing_root_lists_nothing() {
        assert!(
            SessionCache::default()
                .scan(Path::new("/nonexistent/panoptes/projects"))
                .is_empty()
        );
    }

    #[test]
    fn a_long_prompt_is_cut_for_a_title() {
        let long = "x".repeat(200);
        assert_eq!(first_line(&long).chars().count(), 121);
        assert_eq!(first_line("\n  short title\nand more"), "short title");
    }
}
