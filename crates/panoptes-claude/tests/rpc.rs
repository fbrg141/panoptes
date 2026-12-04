//! The adapter against a scripted stand-in for `claude -p` that replays the
//! recorded transcripts (`fixtures/fake_claude.py`), so the process handling
//! and the protocol are tested without a real Claude Code or a model.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use panoptes_claude::{ClaudeHarness, ClaudeInstall};
use panoptes_harness::{
    AgentSession, Answer, Block, Harness, HarnessError, HarnessErrorKind, HarnessEvent,
    ImageAttachment, PromptMode, PromptOutcome, Role, SessionSettings, StartSession, ToolKind,
    ToolOutput, ToolStatus,
};
use tokio::sync::mpsc::UnboundedReceiver;

const TEXT_PROMPT: &str = "Reply with exactly: hello from the probe";
const TOOL_PROMPT: &str =
    "Read hello.txt in the current directory and reply with its exact contents, nothing else.";
const SECOND_PROMPT: &str = "Now reply with exactly: second";
const INTERRUPT_PROMPT: &str = "Count slowly from 1 to 200, one number per line, and write a \
short sentence about each number. Do not use any tools.";
/// The folder the stand-in keeps sessions in, inside each test's own working
/// directory so tests cannot see each other's files.
const PROJECTS: &str = ".claude-fake-projects";

/// A working directory of its own, removed when the test ends.
struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "panoptes-claude-{}-{name}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self {
            dir: dir.canonicalize().unwrap_or(dir),
        }
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn projects(&self) -> PathBuf {
        self.dir.join(PROJECTS)
    }

    fn harness(&self) -> ClaudeHarness {
        ClaudeHarness::with_projects(
            ClaudeInstall {
                program: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/fake_claude.py"),
                path_env: std::env::var_os("PATH").unwrap_or_default(),
            },
            self.projects(),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn start_with(
    scratch: &Scratch,
    request: StartSession,
) -> (Box<dyn AgentSession>, UnboundedReceiver<HarnessEvent>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let session = scratch.harness().start_session(request, tx).await.unwrap();
    (session, rx)
}

async fn start(scratch: &Scratch) -> (Box<dyn AgentSession>, UnboundedReceiver<HarnessEvent>) {
    start_with(scratch, StartSession::new(scratch.path())).await
}

/// Collects events until one matches `done`, failing after a few seconds.
async fn until(
    rx: &mut UnboundedReceiver<HarnessEvent>,
    done: impl Fn(&HarnessEvent) -> bool,
) -> Vec<HarnessEvent> {
    let mut events = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = rx.recv().await {
            let finished = done(&event);
            events.push(event);
            if finished {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out; events so far: {events:?}"));
    events
}

fn settled(events: &[HarnessEvent]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, HarnessEvent::RunSettled { .. }))
}

fn reply_text(events: &[HarnessEvent]) -> String {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            HarnessEvent::MessageCompleted { message } if message.role == Role::Assistant => {
                message.blocks.iter().rev().find_map(|block| match block {
                    Block::Text { text } => Some(text.clone()),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("an assistant reply")
}

fn call_states(events: &[HarnessEvent], id: &str) -> Vec<panoptes_harness::ToolCall> {
    events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::BlockStarted {
                block: Block::ToolCall(call),
                ..
            } if call.id == id => Some((**call).clone()),
            HarnessEvent::ToolCallUpdated { call } if call.id == id => Some((**call).clone()),
            _ => None,
        })
        .collect()
}

fn stored_calls(messages: &[panoptes_harness::Message]) -> Vec<panoptes_harness::ToolCall> {
    messages
        .iter()
        .flat_map(|message| &message.blocks)
        .filter_map(|block| match block {
            Block::ToolCall(call) => Some((**call).clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_prompt_streams_its_text_and_settles() {
    let scratch = Scratch::new("text");
    let (session, mut rx) = start(&scratch).await;
    let reference = session.harness_ref();
    assert_eq!(reference.harness, "claude");
    assert_eq!(reference.cwd, scratch.path().to_string_lossy());
    assert!(reference.locator.ends_with(".jsonl"));
    assert_eq!(
        Path::new(&reference.locator).file_stem().unwrap().to_str(),
        Some(reference.id.as_str())
    );

    let outcome = session
        .prompt(TEXT_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    assert_eq!(outcome, PromptOutcome::Started);
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;

    assert_eq!(events.first(), Some(&HarnessEvent::RunStarted));
    assert!(events.iter().any(|event| matches!(
        event,
        HarnessEvent::BlockDelta {
            kind: panoptes_harness::DeltaKind::Text,
            ..
        }
    )));
    assert_eq!(reply_text(&events), "hello from the probe");
    assert_eq!(
        events.last(),
        Some(&HarnessEvent::RunSettled { aborted: false })
    );
    // The prompt keeps the id its session row has.
    let prompt = events
        .iter()
        .find_map(|event| match event {
            HarnessEvent::MessageCompleted { message } if message.role == Role::User => {
                Some(message.id.clone())
            }
            _ => None,
        })
        .expect("the prompt");
    assert_eq!(prompt, "00000000-0000-4000-8000-000000000004");

    // The turn is on disk, so the window can reload it.
    assert!(Path::new(&reference.locator).is_file());
    let stored = session.history().await.unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].id, prompt);
    assert_eq!(stored[1].id, "msg_test_0001");
    session.shutdown().await;
}

#[tokio::test]
async fn a_tool_call_is_one_value_updated_in_place() {
    let scratch = Scratch::new("tool");
    let (session, mut rx) = start(&scratch).await;
    session
        .prompt(TOOL_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;

    let states = call_states(&events, "toolu_test_0001");
    assert_eq!(
        states.iter().map(|call| call.status).collect::<Vec<_>>(),
        [ToolStatus::Pending, ToolStatus::Running, ToolStatus::Done]
    );
    let live = states.last().expect("the finished call");
    assert_eq!(live.kind, ToolKind::Read);
    assert_eq!(
        live.subject.as_deref(),
        Some("/Users/example/work/demo/hello.txt")
    );
    assert_eq!(
        live.output,
        Some(ToolOutput::Text {
            text: "1\thello from a scratch file\n2\t".into()
        })
    );

    // History gives the same call: one value, not a second one.
    let stored = stored_calls(&session.history().await.unwrap());
    assert_eq!(stored.len(), 1);
    assert_eq!(&stored[0], live);
    session.shutdown().await;
}

#[tokio::test]
async fn history_keeps_the_ids_messages_streamed_under() {
    let scratch = Scratch::new("ids");
    let (session, mut rx) = start(&scratch).await;
    let mut streamed = Vec::new();
    for prompt in [TOOL_PROMPT, SECOND_PROMPT] {
        session
            .prompt(prompt.into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap();
        let events = until(&mut rx, |event| {
            matches!(event, HarnessEvent::RunSettled { .. })
        })
        .await;
        for event in events {
            if let HarnessEvent::MessageCompleted { message } = event {
                let seen = (message.role, message.id);
                if streamed.last() != Some(&seen) {
                    streamed.push(seen);
                }
            }
        }
        let history: Vec<(Role, String)> = session
            .history()
            .await
            .unwrap()
            .into_iter()
            .map(|message| (message.role, message.id))
            .collect();
        assert_eq!(history, streamed, "after {prompt:.20}");
    }
    assert_eq!(streamed.len(), 5);
    session.shutdown().await;
}

#[tokio::test]
async fn a_resumed_session_continues_the_same_conversation() {
    let scratch = Scratch::new("resume");
    let (first, mut rx) = start(&scratch).await;
    let reference = first.harness_ref();
    first
        .prompt(TOOL_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    let mut streamed: Vec<String> = Vec::new();
    for event in events {
        if let HarnessEvent::MessageCompleted { message } = event
            && streamed.last() != Some(&message.id)
        {
            streamed.push(message.id);
        }
    }
    assert_eq!(streamed.len(), 3);
    first.shutdown().await;

    let mut request = StartSession::new(scratch.path());
    request.resume = Some(reference.locator.clone());
    let (second, mut rx) = start_with(&scratch, request).await;
    assert_eq!(second.harness_ref().id, reference.id);
    assert_eq!(second.harness_ref().locator, reference.locator);

    let stored = second.history().await.unwrap();
    let stored_ids: Vec<String> = stored.iter().map(|message| message.id.clone()).collect();
    for id in &streamed {
        assert!(stored_ids.contains(id), "{id} was lost on resume");
    }

    second
        .prompt(SECOND_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    assert_eq!(reply_text(&events), "second");
    // The new turn continues the file the first session wrote.
    let after = second.history().await.unwrap();
    assert_eq!(after.len(), 5);
    assert_eq!(after[4].id, "msg_test_0004");
    second.shutdown().await;
}

#[tokio::test]
async fn an_aborted_run_ends_as_stopped() {
    let scratch = Scratch::new("interrupt");
    let (session, mut rx) = start(&scratch).await;
    session
        .prompt(INTERRUPT_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    // The turn blocks until it is interrupted, after its first text.
    let events = until(&mut rx, |event| matches!(event, HarnessEvent::BlockDelta { kind, .. } if *kind == panoptes_harness::DeltaKind::Text)).await;
    assert!(!settled(&events));

    session.abort().await.unwrap();
    let mut seen = events;
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    seen.extend(events.iter().cloned());
    assert_eq!(
        events.last(),
        Some(&HarnessEvent::RunSettled { aborted: true })
    );
    let stopped = events
        .iter()
        .rev()
        .find_map(|event| match event {
            HarnessEvent::MessageCompleted { message } if message.role == Role::Assistant => {
                Some(message.stopped)
            }
            _ => None,
        })
        .expect("the cut-off reply");
    assert!(stopped);

    // The CLI reports an interrupted turn with exit code 1 once stdin closes.
    // That is its own report, not a second settle.
    session.shutdown().await;
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::Exited { .. })
    })
    .await;
    seen.extend(events);
    assert_eq!(
        seen.iter()
            .filter(|event| matches!(event, HarnessEvent::RunSettled { .. }))
            .count(),
        1
    );
    let Some(HarnessEvent::Exited { code, stderr_tail }) = seen.last() else {
        unreachable!()
    };
    assert_eq!(*code, Some(1));
    assert!(stderr_tail.is_empty());
}

#[tokio::test]
async fn the_flags_are_the_recorded_ones_and_the_model_is_left_alone() {
    let scratch = Scratch::new("flags");
    let (session, mut rx) = start(&scratch).await;
    session
        .prompt("argv".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    let flags = reply_text(&events);
    for expected in [
        "-p",
        "--input-format stream-json",
        "--output-format stream-json",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--session-id",
    ] {
        assert!(flags.contains(expected), "{expected} missing from {flags}");
    }
    // The user's model choice is Claude Code's own setting.
    assert!(!flags.contains("--model"), "{flags}");
    assert!(!flags.contains("--resume"), "{flags}");
    assert!(!flags.contains("--disallowed-tools"), "{flags}");
    assert!(!flags.contains("--append-system-prompt"), "{flags}");
    session.shutdown().await;
}

#[tokio::test]
async fn a_read_only_session_cannot_use_the_writing_tools() {
    let scratch = Scratch::new("readonly");
    let mut request = StartSession::new(scratch.path());
    request.read_only = true;
    let (session, mut rx) = start_with(&scratch, request).await;
    assert!(!session.unguarded_tools());
    session
        .prompt("argv".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    let flags = reply_text(&events);
    assert!(
        flags.contains("--disallowed-tools Bash,Edit,Write,MultiEdit,NotebookEdit"),
        "{flags}"
    );
    session.shutdown().await;
}

#[tokio::test]
async fn a_writable_session_is_never_reported_as_unguarded() {
    // Claude Code's own permission settings guard every call, and headless a
    // call they do not allow is denied instead of run.
    let scratch = Scratch::new("guarded");
    let (session, _rx) = start(&scratch).await;
    assert!(!session.unguarded_tools());
    session.shutdown().await;
}

#[tokio::test]
async fn profile_instructions_are_appended_at_startup() {
    let scratch = Scratch::new("instructions");
    let mut request = StartSession::new(scratch.path());
    request.instructions = Some("Prefer small changes.".into());
    let (session, mut rx) = start_with(&scratch, request).await;
    session
        .prompt("argv".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    assert!(
        reply_text(&events).contains("--append-system-prompt Prefer small changes."),
        "{}",
        reply_text(&events)
    );
    session.shutdown().await;
}

#[tokio::test]
async fn images_travel_with_the_prompt() {
    let scratch = Scratch::new("images");
    let (session, mut rx) = start(&scratch).await;
    session
        .prompt(
            "images".into(),
            vec![ImageAttachment {
                mime_type: "image/png".into(),
                data: "iVBORw0K".into(),
            }],
            PromptMode::Start,
        )
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    assert_eq!(reply_text(&events), "blocks=text,image:image/png");
    session.shutdown().await;
}

#[tokio::test]
async fn a_crash_reports_the_exit_code_and_stderr() {
    let scratch = Scratch::new("crash");
    let (session, mut rx) = start(&scratch).await;
    session
        .prompt("crash".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let events = until(&mut rx, |event| {
        matches!(event, HarnessEvent::Exited { .. })
    })
    .await;
    let Some(HarnessEvent::Exited { code, stderr_tail }) = events.last() else {
        unreachable!()
    };
    assert_eq!(*code, Some(7));
    assert!(stderr_tail.contains("fake claude crashed"), "{stderr_tail}");
    let error = session
        .prompt("again".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap_err();
    assert_eq!(
        HarnessError::kind_of(&error),
        Some(HarnessErrorKind::NotRunning)
    );
}

#[tokio::test]
async fn a_second_prompt_while_the_first_runs_is_refused() {
    let scratch = Scratch::new("busy");
    let (session, mut rx) = start(&scratch).await;
    session
        .prompt(INTERRUPT_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    until(&mut rx, |event| {
        matches!(event, HarnessEvent::BlockDelta { .. })
    })
    .await;
    let error = session
        .prompt("and another".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap_err();
    assert_eq!(
        HarnessError::kind_of(&error),
        Some(HarnessErrorKind::Rejected),
        "{error}"
    );
    // A prompt that has to wait has no meaning here, so it is refused too.
    let error = session
        .prompt("later".into(), Vec::new(), PromptMode::FollowUp)
        .await
        .unwrap_err();
    assert_eq!(
        HarnessError::kind_of(&error),
        Some(HarnessErrorKind::Rejected)
    );
    session.abort().await.unwrap();
    until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    session.shutdown().await;
}

#[tokio::test]
async fn what_the_adapter_does_not_do_stays_unsupported() {
    let scratch = Scratch::new("unsupported");
    let (session, _rx) = start(&scratch).await;
    assert_eq!(
        session.settings().await.unwrap(),
        SessionSettings::default()
    );
    assert!(session.models().await.unwrap().is_empty());
    assert!(session.commands().await.unwrap().is_empty());
    for error in [
        session.set_model("anything".into()).await.unwrap_err(),
        session.set_thinking_level("high".into()).await.unwrap_err(),
        session
            .set_toggle("anything".into(), true)
            .await
            .unwrap_err(),
        session
            .answer("q1".into(), Answer::Cancelled)
            .await
            .unwrap_err(),
    ] {
        assert_eq!(
            HarnessError::kind_of(&error),
            Some(HarnessErrorKind::Rejected),
            "{error}"
        );
    }
    session.shutdown().await;
}

#[tokio::test]
async fn commands_after_shutdown_fail_fast() {
    let scratch = Scratch::new("shutdown");
    let (session, _rx) = start(&scratch).await;
    session.shutdown().await;
    let started = std::time::Instant::now();
    let error = session
        .prompt("anything".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap_err();
    assert_eq!(
        HarnessError::kind_of(&error),
        Some(HarnessErrorKind::NotRunning)
    );
    let error = session.abort().await.unwrap_err();
    assert_eq!(
        HarnessError::kind_of(&error),
        Some(HarnessErrorKind::NotRunning)
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn a_new_session_needs_a_working_directory() {
    let scratch = Scratch::new("nocwd");
    let file = scratch.path().join("a-file");
    std::fs::write(&file, "x\n").unwrap();
    for cwd in [scratch.path().join("missing"), file] {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let error = scratch
            .harness()
            .start_session(StartSession::new(&cwd), tx)
            .await
            .err()
            .expect("a new session must not fall back to the filesystem root");
        assert!(format!("{error:#}").contains(&cwd.to_string_lossy().into_owned()));
    }
}

#[tokio::test]
async fn an_old_session_opens_read_only_when_its_folder_is_gone() {
    let scratch = Scratch::new("missing");
    let (session, mut rx) = start(&scratch).await;
    let reference = session.harness_ref();
    session
        .prompt(TEXT_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    session.shutdown().await;

    let mut request = StartSession::new(scratch.path().join("deleted"));
    request.resume = Some(reference.locator.clone());
    let (session, _rx) = start_with(&scratch, request).await;
    assert_eq!(session.harness_ref().cwd, "/");
    assert!(!session.unguarded_tools());
    // The conversation is still there to read.
    assert_eq!(session.history().await.unwrap().len(), 2);
    session.shutdown().await;
}

#[tokio::test]
async fn the_sessions_list_reads_the_folder_claude_writes() {
    let scratch = Scratch::new("list");
    let harness = scratch.harness();
    assert!(harness.list_sessions().await.unwrap().is_empty());

    let (session, mut rx) = start(&scratch).await;
    session
        .prompt(TOOL_PROMPT.into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    until(&mut rx, |event| {
        matches!(event, HarnessEvent::RunSettled { .. })
    })
    .await;
    session.shutdown().await;

    let sessions = harness.list_sessions().await.unwrap();
    assert_eq!(sessions.len(), 1);
    let discovered = &sessions[0];
    assert_eq!(discovered.harness_ref.id, session.harness_ref().id);
    assert_eq!(discovered.harness_ref.harness, "claude");
    assert_eq!(
        discovered.harness_ref.locator,
        session.harness_ref().locator
    );
    assert_eq!(discovered.harness_ref.cwd, scratch.path().to_string_lossy());
    assert_eq!(
        discovered.title,
        "Read hello.txt in the current directory and reply with its exact contents, nothing else."
    );
    assert_eq!(discovered.message_count, 3);
}
