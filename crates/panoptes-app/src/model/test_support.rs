//! Proptest strategies for harness events, messages, the session listings the
//! sidebar reads and the app's own event-log lines. Dev-dependencies are
//! visible only to a crate's own tests, so each test crate keeps the
//! generator families it consumes: the file-tree strategies core tests use
//! live in `panoptes-core/src/test_support.rs`.

use proptest::prelude::*;

use panoptes_core::service::{Session, TurnSummary};

use panoptes_harness::{
    Approval, Block, DeltaKind, HarnessEvent, Message, NoticeLevel, PromptMode, Question,
    QuestionKind, QueuedPrompt, Role, StopReason, ToolCall, ToolImage, ToolKind, ToolOutput,
    ToolStatus, Usage,
};

/// The ids streaming events refer to. A small pool, so generated events
/// repeatedly hit the same message the way a real run does.
fn message_ref() -> impl Strategy<Value = String> {
    prop::sample::select(vec!["m1".to_string(), "m2".to_string(), "m3".to_string()])
}

fn small_text() -> impl Strategy<Value = String> {
    "[a-z ]{0,6}"
}

fn small_id() -> impl Strategy<Value = String> {
    "[a-z0-9]{1,4}"
}

/// A tool call's input: `null` while it streams, or a small value.
fn arb_input() -> impl Strategy<Value = serde_json::Value> {
    prop_oneof![
        Just(serde_json::Value::Null),
        "[a-z]{0,4}".prop_map(serde_json::Value::String),
        (0u64..1000).prop_map(serde_json::Value::from),
        "[a-z]{1,2}".prop_map(|key| serde_json::json!({key: true})),
    ]
}

pub fn arb_role() -> impl Strategy<Value = Role> {
    prop_oneof![Just(Role::User), Just(Role::Assistant), Just(Role::Other),]
}

pub fn arb_tool_kind() -> impl Strategy<Value = ToolKind> {
    prop_oneof![
        Just(ToolKind::Read),
        Just(ToolKind::Edit),
        Just(ToolKind::Search),
        Just(ToolKind::Execute),
        Just(ToolKind::Other),
    ]
}

fn arb_tool_status() -> impl Strategy<Value = ToolStatus> {
    prop_oneof![
        Just(ToolStatus::Pending),
        Just(ToolStatus::Running),
        Just(ToolStatus::Done),
        Just(ToolStatus::Failed),
    ]
}

fn arb_delta_kind() -> impl Strategy<Value = DeltaKind> {
    prop_oneof![
        Just(DeltaKind::Text),
        Just(DeltaKind::Thinking),
        Just(DeltaKind::ToolArgs),
    ]
}

fn arb_notice_level() -> impl Strategy<Value = NoticeLevel> {
    prop_oneof![
        Just(NoticeLevel::Info),
        Just(NoticeLevel::Warning),
        Just(NoticeLevel::Error),
    ]
}

fn arb_stop_reason() -> impl Strategy<Value = StopReason> {
    prop_oneof![
        Just(StopReason::Finished),
        Just(StopReason::ToolUse),
        Just(StopReason::MaxTokens),
        Just(StopReason::Error),
        Just(StopReason::Aborted),
    ]
}

/// One change a tool call makes to a file.
fn arb_file_edit() -> impl Strategy<Value = panoptes_harness::FileEdit> {
    (
        "[a-z]{1,4}/[a-z]{1,4}\\.[a-z]{1,3}",
        proptest::option::of(small_text()),
        small_text(),
    )
        .prop_map(|(path, old_text, new_text)| panoptes_harness::FileEdit {
            path,
            old_text,
            new_text,
        })
}

fn arb_tool_output() -> impl Strategy<Value = ToolOutput> {
    prop_oneof![
        small_text().prop_map(|text| ToolOutput::Text { text }),
        (small_text(), proptest::option::of(0i32..4))
            .prop_map(|(text, exit_code)| ToolOutput::Shell { text, exit_code }),
        (
            prop::collection::vec(arb_file_edit(), 0..3),
            proptest::option::of(small_text()),
        )
            .prop_map(|(edits, text)| ToolOutput::Edits { edits, text }),
    ]
}

fn arb_tool_image() -> impl Strategy<Value = ToolImage> {
    (Just("image/png"), "[A-Za-z0-9]{0,8}").prop_map(|(mime_type, data)| ToolImage {
        mime_type: mime_type.to_string(),
        data,
    })
}

fn arb_tool_call() -> impl Strategy<Value = ToolCall> {
    (
        small_id(),
        prop::sample::select(vec![
            "read".to_string(),
            "edit".to_string(),
            "bash".to_string(),
            "list".to_string(),
        ]),
        arb_tool_kind(),
        proptest::option::of(small_text()),
        arb_input(),
        arb_tool_status(),
        proptest::option::of(arb_tool_output()),
        prop::collection::vec(arb_tool_image(), 0..2),
        proptest::option::of(0i64..100_000),
        proptest::option::of(0i64..100_000),
    )
        .prop_map(
            |(id, name, kind, subject, input, status, output, images, started_at, ended_at)| {
                ToolCall {
                    id,
                    name,
                    kind,
                    subject,
                    input,
                    status,
                    output,
                    images,
                    started_at,
                    ended_at,
                }
            },
        )
}

pub fn arb_block() -> BoxedStrategy<Block> {
    prop_oneof![
        small_text().prop_map(|text| Block::Text { text }),
        small_text().prop_map(|text| Block::Thinking { text }),
        arb_tool_call().prop_map(|call| Block::ToolCall(Box::new(call))),
        (Just("image/png"), proptest::option::of("[A-Za-z0-9]{0,8}")).prop_map(
            |(mime_type, data)| Block::Image {
                mime_type: mime_type.to_string(),
                data
            }
        ),
    ]
    .boxed()
}

fn arb_usage() -> impl Strategy<Value = Usage> {
    (
        proptest::option::of("[a-z-]{1,10}"),
        proptest::option::of("[a-z]{1,8}"),
        0u64..50_000,
        0u64..50_000,
        0u64..50_000,
        0u64..50_000,
        proptest::option::of(0.0f64..100.0),
        proptest::option::of(arb_stop_reason()),
        proptest::option::of(0i64..100_000),
    )
        .prop_map(
            |(
                model,
                provider,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
                cost,
                stop_reason,
                ended_at,
            )| {
                Usage {
                    model,
                    provider,
                    input_tokens,
                    output_tokens,
                    cache_read_tokens,
                    cache_write_tokens,
                    cost,
                    stop_reason,
                    ended_at,
                }
            },
        )
}

pub fn arb_message() -> impl Strategy<Value = Message> {
    (
        small_id(),
        arb_role(),
        prop::collection::vec(arb_block(), 0..3),
        proptest::option::of(0i64..100_000),
        proptest::option::of(small_text()),
        any::<bool>(),
        proptest::option::of(arb_usage().prop_map(Box::new)),
    )
        .prop_map(
            |(id, role, blocks, timestamp, error, stopped, usage)| Message {
                id,
                role,
                blocks,
                timestamp,
                error,
                stopped,
                usage,
            },
        )
}

fn arb_question_kind() -> BoxedStrategy<QuestionKind> {
    prop_oneof![
        prop::collection::vec(small_text(), 0..3)
            .prop_map(|options| QuestionKind::Select { options }),
        Just(QuestionKind::Confirm),
        proptest::option::of(small_text())
            .prop_map(|placeholder| QuestionKind::Input { placeholder }),
        proptest::option::of(small_text()).prop_map(|prefill| QuestionKind::Editor { prefill }),
    ]
    .boxed()
}

fn arb_question() -> impl Strategy<Value = Question> {
    (
        small_id(),
        small_text(),
        proptest::option::of(small_text()),
        arb_question_kind(),
        proptest::option::of(0i64..100_000),
    )
        .prop_map(|(id, title, message, kind, expires_at)| Question {
            id,
            title,
            message,
            kind,
            expires_at,
        })
}

fn arb_approval() -> impl Strategy<Value = Approval> {
    (
        small_id(),
        small_id(),
        small_text(),
        proptest::option::of(small_text()),
        proptest::option::of(small_text()),
        proptest::option::of(0i64..100_000),
    )
        .prop_map(
            |(id, tool_call_id, title, message, subject, expires_at)| Approval {
                id,
                tool_call_id,
                title,
                message,
                subject,
                expires_at,
            },
        )
}

fn arb_queued_prompt() -> impl Strategy<Value = QueuedPrompt> {
    (
        small_id(),
        small_text(),
        prop_oneof![
            Just(PromptMode::Start),
            Just(PromptMode::Steer),
            Just(PromptMode::FollowUp),
        ],
    )
        .prop_map(|(id, text, mode)| QueuedPrompt { id, text, mode })
}

/// One harness event, drawing on a small message-id pool so streaming
/// events meet the messages they belong to.
pub fn arb_event() -> BoxedStrategy<HarnessEvent> {
    prop_oneof![
        Just(HarnessEvent::RunStarted),
        (message_ref(), arb_role())
            .prop_map(|(message_id, role)| HarnessEvent::MessageStarted { message_id, role }),
        (message_ref(), 0usize..4, arb_block()).prop_map(|(message_id, index, block)| {
            HarnessEvent::BlockStarted {
                message_id,
                index,
                block,
            }
        }),
        (message_ref(), 0usize..4, arb_delta_kind(), small_text()).prop_map(
            |(message_id, index, kind, delta)| HarnessEvent::BlockDelta {
                message_id,
                index,
                kind,
                delta,
            }
        ),
        arb_message().prop_map(|message| HarnessEvent::MessageCompleted { message }),
        arb_tool_call().prop_map(|call| HarnessEvent::ToolCallUpdated {
            call: Box::new(call)
        }),
        prop::collection::vec(arb_queued_prompt(), 0..3)
            .prop_map(|queued| HarnessEvent::QueueChanged { queued }),
        any::<bool>().prop_map(|aborted| HarnessEvent::RunSettled { aborted }),
        proptest::option::of(small_text()).prop_map(|title| HarnessEvent::TitleChanged { title }),
        (arb_notice_level(), small_text())
            .prop_map(|(level, text)| HarnessEvent::Notice { level, text }),
        arb_question().prop_map(|question| HarnessEvent::Question { question }),
        arb_approval().prop_map(|approval| HarnessEvent::Approval { approval }),
        (proptest::option::of(0i32..5), small_text())
            .prop_map(|(code, stderr_tail)| HarnessEvent::Exited { code, stderr_tail }),
        Just(HarnessEvent::Raw {
            payload: serde_json::Value::Null,
        }),
    ]
    .boxed()
}

/// A bounded sequence of harness events, small enough that every case folds
/// in microseconds and shrinking stays quick.
pub fn arb_events(max: usize) -> impl Strategy<Value = Vec<HarnessEvent>> {
    prop::collection::vec(arb_event(), 0..max)
}

/// The event names the log actually carries, the four the Revamp section
/// counts, and names no code writes, so a fold is never tested only on what
/// it happens to know.
fn arb_log_event_name() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => prop::sample::select(vec![
            "sessionStarted".to_string(),
            "runStarted".to_string(),
            "turnUndone".to_string(),
            "undoRestored".to_string(),
            "undoConflicted".to_string(),
        ]),
        3 => prop::sample::select(vec![
            "modelCall".to_string(),
            "toolCall".to_string(),
            "status".to_string(),
            "asked".to_string(),
            "laneCreated".to_string(),
        ]),
        1 => "[a-zA-Z]{0,10}",
    ]
}

/// An `at` the writer always sets, and the shapes a damaged line can hold
/// instead: absent, text, or a fraction.
fn arb_log_timestamp() -> impl Strategy<Value = Option<serde_json::Value>> {
    prop_oneof![
        6 => (-2_000_000_000_000i64..2_000_000_000_000i64)
            .prop_map(|at| Some(serde_json::Value::from(at))),
        1 => Just(Some(serde_json::Value::String("yesterday".into()))),
        1 => Just(Some(serde_json::json!(1.5))),
        1 => Just(None),
    ]
}

/// One line of the app's event log as `eventlog::read` hands it over: an
/// event name, a timestamp, and the fields the log also records around them.
pub fn arb_log_line() -> impl Strategy<Value = serde_json::Value> {
    (
        arb_log_event_name(),
        arb_log_timestamp(),
        small_text(),
        prop::collection::vec("[a-z/]{0,8}", 0..3),
        any::<bool>(),
    )
        .prop_map(|(event, at, key, paths, carries_fields)| {
            let mut line = serde_json::Map::new();
            if let Some(at) = at {
                line.insert("at".into(), at);
            }
            line.insert("event".into(), serde_json::Value::String(event));
            if carries_fields {
                line.insert("key".into(), serde_json::Value::String(key));
                line.insert(
                    "editedPaths".into(),
                    serde_json::Value::Array(
                        paths.into_iter().map(serde_json::Value::String).collect(),
                    ),
                );
                line.insert(
                    "message".into(),
                    serde_json::Value::String("a claimed fact".into()),
                );
            }
            serde_json::Value::Object(line)
        })
}

/// A bounded log, in the order `eventlog::read` returns it.
pub fn arb_log_events(max: usize) -> impl Strategy<Value = Vec<serde_json::Value>> {
    prop::collection::vec(arb_log_line(), 0..max)
}

/// The authoritative completed form of a streamed message.
pub fn message_completed(message: Message) -> HarnessEvent {
    HarnessEvent::MessageCompleted { message }
}

/// One session in the sidebar's listing: Panoptes-owned fields are random,
/// and ids may be absent the way unadopted conversations' are.
fn arb_session() -> impl Strategy<Value = Session> {
    (
        small_text(),
        proptest::option::of(1i64..100),
        proptest::option::of(1i64..50),
        prop::collection::vec(small_text(), 0..2),
        0i64..10_000,
        0i64..10_000,
        0u32..500,
        proptest::option::of("[a-z0-9]{1,4}"),
        proptest::option::of(1i64..50),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(
                title,
                id,
                lane_id,
                tags,
                created_at,
                updated_at,
                message_count,
                parent_locator,
                project_id,
                pinned,
                archived,
                open,
            )| {
                Session {
                    key: String::new(),
                    id,
                    lane_id,
                    harness: "pi".to_string(),
                    // Harness refs grow through adapters; generating them
                    // changes nothing the sidebar reads.
                    harness_ref: None,
                    cwd: "/work".to_string(),
                    title,
                    tags,
                    created_at,
                    updated_at,
                    message_count,
                    parent_locator,
                    project_root: "/work".to_string(),
                    checkout: None,
                    project_id,
                    pinned,
                    archived,
                    open,
                }
            },
        )
}

/// Up to `max` sessions with distinct keys: the sidebar's input is a set of
/// sessions, and ordering properties may permute them freely.
pub fn arb_sessions(max: usize) -> impl Strategy<Value = Vec<Session>> {
    (0usize..=max).prop_flat_map(move |count| {
        prop::collection::vec(arb_session(), count).prop_map(|sessions| {
            sessions
                .into_iter()
                .enumerate()
                .map(|(index, mut session)| {
                    session.key = format!("s-{index}");
                    session
                })
                .collect()
        })
    })
}

/// A session set and an independent permutation of it, for ordering
/// properties that must see the same set in several input orders.
pub fn arb_sessions_permuted(max: usize) -> impl Strategy<Value = (Vec<Session>, Vec<Session>)> {
    arb_sessions(max).prop_flat_map(|sessions| {
        let count = sessions.len();
        let same = sessions.clone();
        (
            Just(sessions),
            prop::collection::vec(0u64..1_000_000_000, count).prop_map(move |keys| {
                let mut indexed: Vec<(u64, Session)> = keys.into_iter().zip(same.clone()).collect();
                indexed.sort_by_key(|(key, _)| *key);
                indexed.into_iter().map(|(_, session)| session).collect()
            }),
        )
    })
}

/// One to five turns of one lane, in order, some of whose prompts never got a
/// message id: a turn the harness handled outright leaves no way to find it
/// from the transcript.
pub fn arb_turn_summaries() -> impl Strategy<Value = Vec<TurnSummary>> {
    prop::collection::vec(any::<bool>(), 1..6).prop_map(|messaged| {
        messaged
            .into_iter()
            .enumerate()
            .map(|(index, messaged)| TurnSummary {
                lane_id: 7,
                turn: index as u32 + 1,
                message_id: messaged.then(|| format!("m{index}")),
                prompt_label: format!("prompt {index}"),
                outcome: None,
                started_at: 0,
                settled_at: None,
                worktrees: Vec::new(),
                undo: None,
            })
            .collect()
    })
}
