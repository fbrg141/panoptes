//! Claude Code adapter: one `claude -p` process per open session.
//!
//! Claude Code is Panoptes' second harness, and deliberately a thin one: chat,
//! streamed text, tool calls, history, resume and abort. Everything a session
//! can do here is expressed in the neutral types of `panoptes-harness`, so
//! nothing about Claude Code reaches the app, the service or the store.
//!
//! Claude Code's own permission settings decide every tool call; headless it
//! denies rather than asking the host, so this adapter never asks for an
//! approval. Model choice, thinking levels and slash commands are the user's
//! Claude Code settings, and a session reports them as unsupported by leaving
//! the trait's defaults alone.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use async_trait::async_trait;
use panoptes_harness::{
    AgentSession, Answer, DiscoveredSession, EventSink, Harness, HarnessError, HarnessRef,
    ImageAttachment, Message, PromptMode, PromptOutcome, StartSession,
};
use serde_json::{Value, json};

pub mod locate;
pub mod map;
mod rpc;
pub mod sessions;

pub use locate::{ClaudeInstall, config_dir, locate, project_dir, projects_dir, session_file};

/// The harness name every Claude Code session carries.
pub const HARNESS: &str = "claude";

pub struct ClaudeHarness {
    install: ClaudeInstall,
    projects: PathBuf,
    cache: Arc<Mutex<sessions::SessionCache>>,
}

impl ClaudeHarness {
    /// Uses the session folder Claude Code itself is configured with.
    pub fn new(install: ClaudeInstall) -> Self {
        Self::with_projects(install, projects_dir())
    }

    pub fn with_projects(install: ClaudeInstall, projects: PathBuf) -> Self {
        Self {
            install,
            projects,
            cache: Arc::default(),
        }
    }

    pub fn install(&self) -> &ClaudeInstall {
        &self.install
    }
}

#[async_trait]
impl Harness for ClaudeHarness {
    fn id(&self) -> &'static str {
        HARNESS
    }

    async fn list_sessions(&self) -> anyhow::Result<Vec<DiscoveredSession>> {
        let cache = self.cache.clone();
        let root = self.projects.clone();
        Ok(tokio::task::spawn_blocking(move || cache.lock().unwrap().scan(&root)).await?)
    }

    async fn start_session(
        &self,
        request: StartSession,
        events: EventSink,
    ) -> anyhow::Result<Box<dyn AgentSession>> {
        let cwd = request.cwd.as_path();
        // Old history stays readable if its folder has since been deleted, but
        // a fallback session can never write. A new session needs a real
        // working directory rather than silently starting at the root.
        let (cwd, read_only) = if cwd.is_dir() {
            (cwd, request.read_only)
        } else if request.resume.is_some() {
            (Path::new("/"), true)
        } else {
            anyhow::bail!(
                "Working directory {} does not exist or is not a directory",
                cwd.display()
            );
        };
        // A resumed session is named by the file the store kept; a new one
        // gets its id before it starts, so its file has a name from the first
        // turn on.
        let (id, file, resume) = match request.resume.as_deref() {
            Some(locator) => {
                let file = PathBuf::from(locator);
                let id = file
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .with_context(|| format!("The session to resume has no id in {locator}"))?
                    .to_string();
                (id, file, true)
            }
            None => {
                let id = new_session_id();
                let file = session_file(&self.projects, cwd, &id);
                (id, file, false)
            }
        };
        let running = Arc::new(AtomicBool::new(false));
        let mapper = map::EventMapper::new(running.clone());
        let process = rpc::RpcProcess::spawn(rpc::Spawn {
            install: &self.install,
            cwd,
            session: rpc::SessionStart { id: &id, resume },
            read_only,
            instructions: request.instructions.as_deref(),
            events,
            mapper,
        })?;
        Ok(Box::new(ClaudeSession {
            process,
            harness_ref: HarnessRef {
                harness: HARNESS.to_string(),
                locator: file.to_string_lossy().into_owned(),
                id,
                cwd: cwd.to_string_lossy().into_owned(),
            },
            running,
            file,
        }))
    }
}

struct ClaudeSession {
    process: rpc::RpcProcess,
    harness_ref: HarnessRef,
    /// Whether a run is in flight, as the stream says.
    running: Arc<AtomicBool>,
    /// The session file Claude Code appends the conversation to.
    file: PathBuf,
}

#[async_trait]
impl AgentSession for ClaudeSession {
    fn harness_ref(&self) -> HarnessRef {
        self.harness_ref.clone()
    }

    /// Claude Code always guards its own tools: its permission settings decide
    /// every call, and headless a call they do not allow is denied rather than
    /// run. Panoptes never gets an unguarded session here.
    fn unguarded_tools(&self) -> bool {
        false
    }

    async fn history(&self) -> anyhow::Result<Vec<Message>> {
        let file = self.file.clone();
        let rows = tokio::task::spawn_blocking(move || map::rows(&file)).await??;
        // A window can open in the middle of a turn, where a call has no
        // result yet and has not failed either.
        Ok(map::history(&rows, self.running.load(Ordering::Relaxed)))
    }

    async fn prompt(
        &self,
        text: String,
        images: Vec<ImageAttachment>,
        mode: PromptMode,
    ) -> anyhow::Result<PromptOutcome> {
        // Claude Code's queueing has no recorded semantics, so a prompt that
        // must wait is refused rather than silently dropped or run twice.
        if mode != PromptMode::Start {
            return Err(HarnessError::rejected(
                "Claude Code cannot take a steering or follow-up prompt",
            )
            .into());
        }
        if self.running.load(Ordering::Relaxed) {
            return Err(HarnessError::rejected(
                "Claude Code is still working on the previous prompt",
            )
            .into());
        }
        self.process.prompt(&user_record(&text, &images)).await?;
        Ok(PromptOutcome::Started)
    }

    async fn abort(&self) -> anyhow::Result<()> {
        self.process.interrupt().await
    }

    /// A session shows no question or approval, so there is nothing it can
    /// answer: Claude Code's own settings decide its tool calls.
    async fn answer(&self, _question_id: String, _answer: Answer) -> anyhow::Result<()> {
        Err(HarnessError::rejected("Claude Code asked nothing to answer").into())
    }

    async fn shutdown(&self) {
        self.process.shutdown().await;
    }
}

/// The stdin record that sends one prompt, in the shape Claude Code reads it:
/// a user message whose content is the recorded content-block form.
fn user_record(text: &str, images: &[ImageAttachment]) -> Value {
    let mut content = vec![json!({"type": "text", "text": text})];
    for image in images {
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": image.mime_type,
                "data": image.data,
            },
        }));
    }
    json!({"type": "user", "message": {"role": "user", "content": content}})
}

/// A fresh session id for a new conversation. Claude Code accepts one with
/// `--session-id` and requires it to be a UUID, so this is UUID-shaped:
/// uniqueness is what matters (it names a file in the user's own session
/// folder), not unpredictability.
fn new_session_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let mut seed = nanos ^ pid.rotate_left(32) ^ count.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut mix = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let high = mix();
    let low = mix();
    format!(
        "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
        high >> 32,
        (high >> 16) & 0xffff,
        high & 0x0fff,
        (low >> 48) & 0x0fff,
        low & 0x0000_ffff_ffff_ffff
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_session_id_is_uuid_shaped_and_fresh() {
        let first = new_session_id();
        let second = new_session_id();
        assert_ne!(first, second);
        let parts: Vec<&str> = first.split('-').collect();
        assert_eq!(
            parts.iter().map(|part| part.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        for part in &parts {
            assert!(
                part.chars().all(|c| c.is_ascii_hexdigit()),
                "not hex: {part}"
            );
        }
        assert_eq!(&parts[2][..1], "4", "version 4");
        assert!(matches!(&parts[3][..1], "8" | "9" | "a" | "b"), "variant");
    }

    #[test]
    fn a_prompt_is_a_user_message_with_its_images() {
        let record = user_record(
            "look",
            &[ImageAttachment {
                mime_type: "image/png".into(),
                data: "iVBORw0K".into(),
            }],
        );
        assert_eq!(record["type"], "user");
        assert_eq!(record["message"]["role"], "user");
        assert_eq!(
            record["message"]["content"][0],
            json!({"type": "text", "text": "look"})
        );
        assert_eq!(
            record["message"]["content"][1],
            json!({"type": "image", "source": {
                "type": "base64", "media_type": "image/png", "data": "iVBORw0K",
            }})
        );
    }
}
