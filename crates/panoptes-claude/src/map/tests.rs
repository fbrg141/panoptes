//! The mapper against the recorded Claude Code transcripts.
//!
//! Every record replayed here was recorded from the real CLI (see
//! `tests/fixtures/README.md`); the tests pin what the adapter makes of them,
//! without a process and without a model.

use std::path::Path;

use panoptes_harness::{
    Block, DeltaKind, HarnessEvent, NoticeLevel, Role, StopReason, ToolCall, ToolStatus,
};
use serde_json::Value;

use super::EventMapper;
use super::history::{history, rows};

/// One recorded transcript, as records.
pub fn fixture(name: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("a recorded record"))
        .collect()
}

/// The events one recorded transcript maps to.
fn replay(name: &str) -> Vec<HarnessEvent> {
    let mut mapper = EventMapper::default();
    fixture(name)
        .into_iter()
        .flat_map(|record| mapper.map(record, 0))
        .collect()
}

/// Every state a tool call was reported in, in the order the events gave them.
fn call_states(events: &[HarnessEvent], id: &str) -> Vec<ToolCall> {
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

/// The last completed message a role was given.
fn completed<'a>(events: &'a [HarnessEvent], id: &str) -> Option<&'a panoptes_harness::Message> {
    events.iter().rev().find_map(|event| match event {
        HarnessEvent::MessageCompleted { message } if message.id == id => Some(message),
        _ => None,
    })
}

fn completed_of_role(events: &[HarnessEvent], role: Role) -> Vec<&panoptes_harness::Message> {
    events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::MessageCompleted { message } if message.role == role => Some(message),
            _ => None,
        })
        .collect()
}

fn text_states(events: &[HarnessEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::BlockDelta {
                kind: DeltaKind::Text,
                delta,
                ..
            } => Some(delta.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_recorded_reply_streams_and_then_completes() {
    let events = replay("stream_text.jsonl");

    assert_eq!(events.first(), Some(&HarnessEvent::RunStarted));
    assert!(events.iter().any(|event| matches!(
        event,
        HarnessEvent::MessageStarted { message_id, role }
            if message_id == "msg_test_0001" && *role == Role::Assistant
    )));
    // The recorded deltas arrive per block, and nothing of them is lost.
    assert_eq!(text_states(&events), "hello from the probe");
    assert!(events.iter().any(|event| matches!(
        event,
        HarnessEvent::BlockDelta {
            kind: DeltaKind::Thinking,
            ..
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        HarnessEvent::BlockStarted {
            index: 1,
            block: Block::Text { .. },
            ..
        }
    )));

    let message = completed(&events, "msg_test_0001").expect("the reply");
    assert_eq!(
        message.blocks,
        vec![
            Block::Thinking {
                text: String::new()
            },
            Block::Text {
                text: "hello from the probe".into()
            },
        ]
    );
    let usage = message.usage.as_ref().expect("usage");
    assert_eq!(usage.model.as_deref(), Some("claude-test-model"));
    assert_eq!(usage.provider.as_deref(), Some("anthropic"));
    assert_eq!(
        (
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_read_tokens
        ),
        (10, 20, 0)
    );
    assert_eq!(usage.stop_reason, Some(StopReason::Finished));
    assert_eq!(usage.ended_at, Some(1_767_225_600_020));
    assert!(!message.stopped);

    // The prompt keeps the id its session row has, so a reload finds it again.
    let prompts = completed_of_role(&events, Role::User);
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].id, "00000000-0000-4000-8000-000000000004");
    assert_eq!(
        prompts[0].blocks,
        vec![Block::Text {
            text: "Reply with exactly: hello from the probe".into()
        }]
    );

    assert_eq!(
        events.last(),
        Some(&HarnessEvent::RunSettled { aborted: false })
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, HarnessEvent::RunSettled { .. }))
            .count(),
        1
    );
}

#[test]
fn a_recorded_tool_call_is_one_value_from_start_to_result() {
    let events = replay("tool_read.jsonl");
    let states = call_states(&events, "toolu_test_0001");
    assert_eq!(
        states.iter().map(|call| call.status).collect::<Vec<_>>(),
        [ToolStatus::Pending, ToolStatus::Running, ToolStatus::Done]
    );
    let live = states.last().expect("the finished call");
    assert_eq!(live.kind, panoptes_harness::ToolKind::Read);
    assert_eq!(
        live.subject.as_deref(),
        Some("/Users/example/work/demo/hello.txt")
    );
    // The streamed fragments reassembled into the arguments the record holds.
    assert_eq!(
        live.input["file_path"],
        Value::String("/Users/example/work/demo/hello.txt".into())
    );
    assert_eq!(
        live.output,
        Some(panoptes_harness::ToolOutput::Text {
            text: "1\thello from a scratch file\n2\t".into()
        })
    );
    // The message's times come from the records, so history agrees with them.
    assert_eq!(live.started_at, Some(1_767_225_600_040));
    assert_eq!(live.ended_at, Some(1_767_225_600_050));

    // The message that proposed the call holds the same call, not a second one.
    let tool_messages: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::MessageCompleted { message } => Some(message),
            _ => None,
        })
        .filter(|message| {
            message
                .blocks
                .iter()
                .any(|block| matches!(block, Block::ToolCall(call) if call.id == "toolu_test_0001"))
        })
        .collect();
    assert!(!tool_messages.is_empty());
    for message in tool_messages {
        let calls: Vec<_> = message
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::ToolCall(call) if call.id == "toolu_test_0001"))
            .collect();
        assert_eq!(calls.len(), 1, "the call is one block, not several");
    }
    // The tool result is not a message of its own.
    for message in completed_of_role(&events, Role::User) {
        assert!(
            !message
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Text { text } if text.contains("hello from a scratch file"))),
            "the tool result became a message: {message:?}"
        );
    }
    assert_eq!(
        events.last(),
        Some(&HarnessEvent::RunSettled { aborted: false })
    );
}

#[test]
fn a_recorded_interrupt_stops_the_message_and_the_run() {
    let events = replay("interrupt.jsonl");
    assert_eq!(
        events.last(),
        Some(&HarnessEvent::RunSettled { aborted: true })
    );
    let message = completed(&events, "msg_test_0005").expect("the partial reply");
    assert!(message.stopped);
    assert_eq!(
        message.blocks,
        vec![
            Block::Thinking {
                text: String::new()
            },
            Block::Text {
                text: "1 — One is the first counting number and the multiplicative".into()
            },
        ]
    );
    assert_eq!(
        message.usage.as_ref().and_then(|usage| usage.stop_reason),
        Some(StopReason::Aborted)
    );
    // The interrupt marker is the harness's own note about the abort, not a
    // message the user wrote.
    let prompts: Vec<_> = completed_of_role(&events, Role::User);
    assert_eq!(prompts.len(), 1, "the marker became a message");
    assert_eq!(
        prompts[0].blocks,
        vec![Block::Text {
            text: "Count slowly from 1 to 200, one number per line, and write a short \
sentence about each number. Do not use any tools."
                .into()
        }]
    );
}

#[test]
fn stored_history_groups_rows_by_message_id() {
    let messages = history(&fixture("history.jsonl"), false);
    let ids: Vec<&str> = messages.iter().map(|message| message.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "00000000-0000-4000-8000-000000000025",
            "msg_test_0002",
            "msg_test_0003",
            "00000000-0000-4000-8000-000000000062",
            "msg_test_0004",
        ]
    );
    assert_eq!(
        messages
            .iter()
            .map(|message| message.role)
            .collect::<Vec<_>>(),
        [
            Role::User,
            Role::Assistant,
            Role::Assistant,
            Role::User,
            Role::Assistant
        ]
    );

    let tool = match &messages[1].blocks[..] {
        [Block::ToolCall(call)] => call.as_ref(),
        other => panic!("expected the tool call, got {other:?}"),
    };
    assert_eq!(tool.id, "toolu_test_0001");
    assert_eq!(tool.status, ToolStatus::Done);
    assert_eq!(
        tool.output,
        Some(panoptes_harness::ToolOutput::Text {
            text: "1\thello from a scratch file\n2\t".into()
        })
    );
    assert_eq!(tool.started_at, Some(1_767_225_600_040));
    assert_eq!(tool.ended_at, Some(1_767_225_600_050));

    // Two rows of one model message become one message with both blocks.
    assert_eq!(
        messages[2].blocks,
        vec![
            Block::Thinking {
                text: String::new()
            },
            Block::Text {
                text: "hello from a scratch file".into()
            },
        ]
    );
    assert_eq!(
        messages[4].blocks,
        vec![Block::Text {
            text: "second".into()
        }]
    );
}

#[test]
fn a_call_with_no_result_is_only_failed_once_its_session_is() {
    // A window opened mid-turn reads the file while the call is still
    // running; there the call has no result yet and is not a failure.
    let mut rows = fixture("history.jsonl");
    rows.retain(|row| row["uuid"] != "00000000-0000-4000-8000-000000000041");
    let read = |in_flight| {
        history(&rows, in_flight)
            .iter()
            .flat_map(|message| message.blocks.clone())
            .find_map(|block| match block {
                Block::ToolCall(call) => Some(call.status),
                _ => None,
            })
            .expect("the tool call")
    };
    assert_eq!(read(true), ToolStatus::Running);
    assert_eq!(read(false), ToolStatus::Failed);
}

#[test]
fn stored_history_keeps_the_ids_the_stream_gave() {
    let stored = history(&fixture("history.jsonl"), false);
    let stored_ids: Vec<&str> = stored.iter().map(|message| message.id.as_str()).collect();
    for transcript in ["tool_read.jsonl", "resume.jsonl"] {
        for event in replay(transcript) {
            if let HarnessEvent::MessageCompleted { message } = event {
                assert!(
                    stored_ids.contains(&message.id.as_str()),
                    "{} streamed {} which the stored history does not have",
                    transcript,
                    message.id
                );
            }
        }
    }
}

#[test]
fn stored_history_holds_no_more_than_the_conversation() {
    // The file's bookkeeping rows (an attachment and two last-prompt rows)
    // are not part of the conversation.
    let stored = history(&fixture("history.jsonl"), false);
    assert_eq!(stored.len(), 5);
    let every_row = fixture("history.jsonl");
    assert!(
        every_row
            .iter()
            .any(|row| row["type"] == "attachment" || row["type"] == "last-prompt")
    );
}

#[test]
fn records_the_recordings_do_not_cover_are_skipped() {
    // Claude Code writes these beside the conversation: hook output, account
    // rate limits, its own prompt snapshots, command lists, and whatever a
    // newer version adds. None of them may reach the UI or the event log.
    let mut mapper = EventMapper::default();
    let records = [
        serde_json::json!({"type": "system", "subtype": "hook_started", "hook_name": "SessionStart:startup"}),
        serde_json::json!({"type": "system", "subtype": "hook_progress", "stdout": "{\"async\": true}"}),
        serde_json::json!({"type": "system", "subtype": "commands_changed"}),
        serde_json::json!({"type": "rate_limit_event", "plan": "max"}),
        serde_json::json!({"type": "api-request-blob", "body": "{…}"}),
        serde_json::json!({"type": "control_response", "response": {"request_id": "r1"}}),
        serde_json::json!({"type": "system", "subtype": "permission_denied", "tool_name": "Write"}),
        serde_json::json!({"type": "something_new", "payload": {"anything": true}}),
        serde_json::json!({"record": "with no type at all"}),
    ];
    for record in records {
        assert_eq!(mapper.map(record.clone(), 0), Vec::new(), "mapped {record}");
    }

    let stored = history(
        &[
            serde_json::json!({"type": "session-owner", "uuid": "a"}),
            serde_json::json!({"type": "attachment", "uuid": "b", "attachment": {"type": "date"}}),
            serde_json::json!({"type": "last-prompt", "lastPrompt": "hi"}),
            serde_json::json!({"type": "api-request", "uuid": "c"}),
            serde_json::json!({"type": "cost-state"}),
            serde_json::json!({"type": "system", "subtype": "stop_hook_summary"}),
        ],
        false,
    );
    assert!(stored.is_empty());
}

#[test]
fn a_request_the_adapter_cannot_answer_is_a_warning_not_an_approval() {
    // Claude Code asked the host something no recording pins down (the
    // `can_use_tool` shape). Inventing an approval would show the user a
    // dialog the adapter could not act on, so the user is told what is
    // waiting instead and nothing is answered.
    let mut mapper = EventMapper::default();
    let events = mapper.map(
        serde_json::json!({"type": "control_request", "request_id": "r1",
            "request": {"subtype": "can_use_tool", "tool_name": "Write"}}),
        0,
    );
    assert_eq!(events.len(), 1);
    assert!(matches!(
        &events[0],
        HarnessEvent::Notice { level: NoticeLevel::Warning, text }
            if text.contains("can_use_tool")
    ));
    assert!(!events.iter().any(|event| matches!(
        event,
        HarnessEvent::Approval { .. } | HarnessEvent::Question { .. }
    )));
}

#[test]
fn a_subagent_stream_is_not_this_sessions_conversation() {
    let mut mapper = EventMapper::default();
    let mut record = fixture("stream_text.jsonl")[3].clone();
    record["parent_tool_use_id"] = Value::String("toolu_parent".into());
    assert!(mapper.map(record, 0).is_empty());

    let stored = history(
        &[serde_json::json!({
            "type": "assistant", "isSidechain": true, "uuid": "a",
            "message": {"id": "msg_s", "role": "assistant", "content": [{"type": "text", "text": "sub"}]}
        })],
        false,
    );
    assert!(stored.is_empty());
}

#[test]
fn a_session_file_that_is_not_there_yet_is_an_empty_conversation() {
    let rows = rows(Path::new("/nonexistent/panoptes/session.jsonl"))
        .expect("a missing file is not an error");
    assert!(rows.is_empty());
}
