//! Property tests over Claude Code stream sequences.
//!
//! Two properties, both about one promise: whatever order the recorded record
//! shapes arrive in, the events the mapper emits fold into one consistent
//! conversation.
//!
//! - A whole turn, built from the shapes the recordings pin (a prompt, one or
//!   more model messages of text, thinking and tool calls with their results,
//!   then the turn's result), folds to exactly the conversation it describes.
//! - Any prefix of a recorded transcript folds without leaving a hole: a
//!   cut-off stream is what an abort or a killed process looks like.

use std::collections::{BTreeMap, HashMap, HashSet};

use panoptes_harness::{Block, DeltaKind, HarnessEvent, Role, StopReason, ToolOutput, ToolStatus};
use proptest::prelude::*;
use serde_json::{Value, json};

use super::EventMapper;
use super::live::INTERRUPT_MARKER;
use super::tests::fixture;

/// The session id the recorded streams use.
const SESSION: &str = "00000000-0000-4000-8000-000000000022";

// ---------------------------------------------------------------------------
// A turn, as Claude Code would describe it.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum PlannedBlock {
    Thinking(String),
    Text(String),
    Tool {
        id: String,
        name: String,
        path: String,
        result: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone)]
struct PlannedTurn {
    prompt: String,
    /// One entry per model message. An aborted turn has one message, cut off
    /// inside its first block.
    messages: Vec<Vec<PlannedBlock>>,
    aborted: bool,
}

impl PlannedTurn {
    fn streamed(&self) -> usize {
        if self.aborted { 1 } else { self.messages.len() }
    }
}

fn small_text() -> impl Strategy<Value = String> {
    proptest::collection::vec("[a-z ]{1,4}", 1..3).prop_map(|parts| parts.concat())
}

fn planned_block() -> impl Strategy<Value = PlannedBlock> {
    prop_oneof![
        small_text().prop_map(PlannedBlock::Thinking),
        small_text().prop_map(PlannedBlock::Text),
        ("[a-z/]{3,8}", "[a-z ]{0,8}", any::<bool>()).prop_map(|(path, result, is_error)| {
            PlannedBlock::Tool {
                id: String::new(),
                name: if is_error { "Bash" } else { "Read" }.to_string(),
                path,
                result,
                is_error,
            }
        }),
    ]
}

fn planned_message() -> impl Strategy<Value = Vec<PlannedBlock>> {
    proptest::collection::vec(planned_block(), 1..3)
}

fn planned_turn() -> impl Strategy<Value = PlannedTurn> {
    (
        small_text(),
        proptest::collection::vec(planned_message(), 1..3),
        any::<bool>(),
    )
        .prop_map(|(prompt, mut messages, aborted)| {
            // A tool call's id is unique across the turn; the turn's own
            // numbering keeps the plan checkable.
            for (m, blocks) in messages.iter_mut().enumerate() {
                for (i, block) in blocks.iter_mut().enumerate() {
                    if let PlannedBlock::Tool { id, .. } = block {
                        *id = format!("toolu_{m}_{i}");
                    }
                }
            }
            if aborted {
                // An interrupt cuts the message off inside its first block,
                // before any tool call runs.
                let text = match &messages[0][0] {
                    PlannedBlock::Text(text) | PlannedBlock::Thinking(text) => text.clone(),
                    PlannedBlock::Tool { result, .. } => result.clone(),
                };
                PlannedTurn {
                    prompt,
                    messages: vec![vec![PlannedBlock::Text(
                        text.chars().take(1).collect::<String>(),
                    )]],
                    aborted: true,
                }
            } else {
                PlannedTurn {
                    prompt,
                    messages,
                    aborted: false,
                }
            }
        })
}

/// The time the record at `step` carries, ISO-8601 as Claude Code writes it.
fn stamp(step: usize) -> String {
    let millis = step * 10;
    format!(
        "2026-01-01T00:00:{:02}.{:03}Z",
        millis / 1000,
        millis % 1000
    )
}

/// Splits `text` into the fragments a stream sends it in.
fn fragments(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut at = 0;
    let mut size = 1;
    while at < text.len() {
        let mut end = (at + size).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        parts.push(text[at..end].to_string());
        at = end;
        size = size % 3 + 1;
    }
    if parts.is_empty() {
        parts.push(String::new());
    }
    parts
}

/// The tool input Claude Code streams as `input_json_delta` fragments.
fn tool_input(path: &str) -> Value {
    json!({ "file_path": path })
}

fn stream_event(event: Value) -> Value {
    json!({
        "type": "stream_event", "event": event, "session_id": SESSION,
        "parent_tool_use_id": null, "uuid": "u-stream", "api_message_id": "msg_0",
    })
}

fn delta(index: usize, block: &PlannedBlock, text: &str) -> Value {
    let inner = match block {
        PlannedBlock::Thinking(_) => json!({"type": "thinking_delta", "thinking": text}),
        PlannedBlock::Tool { .. } => json!({"type": "input_json_delta", "partial_json": text}),
        PlannedBlock::Text(_) => json!({"type": "text_delta", "text": text}),
    };
    stream_event(json!({"type": "content_block_delta", "index": index, "delta": inner}))
}

fn assistant(
    message_id: &str,
    block: &PlannedBlock,
    text: &str,
    time: &str,
    aborted: bool,
) -> Value {
    let content = match block {
        PlannedBlock::Thinking(_) => {
            json!({"type": "thinking", "thinking": text, "signature": "s"})
        }
        PlannedBlock::Text(_) => json!({"type": "text", "text": text}),
        PlannedBlock::Tool { id, name, path, .. } => json!({
            "type": "tool_use", "id": id, "name": name, "input": tool_input(path),
        }),
    };
    let mut record = json!({
        "type": "assistant", "session_id": SESSION, "parent_tool_use_id": null,
        "uuid": format!("u-{message_id}"), "timestamp": time, "request_id": "req_1",
        "message": {
            "id": message_id, "role": "assistant", "model": "claude-test-model",
            "content": [content], "stop_reason": null,
            "usage": {"input_tokens": 10, "output_tokens": 20},
        },
    });
    if aborted {
        record["aborted"] = json!(true);
    }
    record
}

fn tool_result(id: &str, result: &str, is_error: bool, time: &str) -> Value {
    json!({
        "type": "user", "session_id": SESSION, "uuid": format!("u-result-{id}"),
        "parent_tool_use_id": null, "timestamp": time,
        "tool_result_meta": [{"id": id, "permission_decision": {"decision": "accept", "source": "config"}}],
        "message": {"role": "user", "content": [{
            "type": "tool_result", "tool_use_id": id, "content": result, "is_error": is_error,
        }]},
    })
}

/// One turn's records, in the order the CLI writes them.
fn records(turn: &PlannedTurn) -> Vec<Value> {
    let mut step = 0;
    let time = |step: &mut usize| {
        *step += 1;
        stamp(*step)
    };
    let mut records = vec![
        json!({
            "type": "system", "subtype": "init", "session_id": SESSION,
            "cwd": "/Users/example/work/demo", "uuid": "u-init",
        }),
        json!({
            "type": "user", "isReplay": true, "session_id": SESSION, "uuid": "u-prompt",
            "parent_tool_use_id": null, "timestamp": time(&mut step),
            "message": {"role": "user", "content": [{"type": "text", "text": turn.prompt}]},
        }),
    ];
    for (m, blocks) in turn.messages.iter().enumerate().take(turn.streamed()) {
        let message_id = format!("msg_{m}");
        records.push(stream_event(json!({
            "type": "message_start",
            "message": {"id": message_id, "role": "assistant", "model": "claude-test-model",
                "content": [], "usage": {"input_tokens": 10, "output_tokens": 20}},
        })));
        for (i, block) in blocks.iter().enumerate() {
            let start = match block {
                PlannedBlock::Thinking(_) => {
                    json!({"type": "thinking", "thinking": "", "signature": ""})
                }
                PlannedBlock::Text(_) => json!({"type": "text", "text": ""}),
                PlannedBlock::Tool { id, name, .. } => {
                    json!({"type": "tool_use", "id": id, "name": name, "input": {}})
                }
            };
            records.push(stream_event(json!({
                "type": "content_block_start", "index": i, "content_block": start,
            })));
            let text = match block {
                PlannedBlock::Thinking(text) | PlannedBlock::Text(text) => text.clone(),
                PlannedBlock::Tool { path, .. } => {
                    serde_json::to_string(&tool_input(path)).unwrap_or_default()
                }
            };
            let parts = fragments(&text);
            if turn.aborted {
                // The interrupt cuts the block off after one fragment.
                records.push(delta(i, block, &parts[0]));
                records.push(assistant(
                    &message_id,
                    block,
                    &parts[0],
                    &time(&mut step),
                    true,
                ));
                break;
            }
            for part in &parts {
                records.push(delta(i, block, part));
            }
            records.push(assistant(
                &message_id,
                block,
                &text,
                &time(&mut step),
                false,
            ));
            records.push(stream_event(
                json!({"type": "content_block_stop", "index": i}),
            ));
        }
        if turn.aborted {
            records.push(json!({
                "type": "user", "session_id": SESSION, "uuid": "u-interrupted",
                "parent_tool_use_id": null, "timestamp": time(&mut step),
                "message": {"role": "user", "content": [{"type": "text", "text": INTERRUPT_MARKER}]},
            }));
            records.push(stream_event(
                json!({"type": "content_block_stop", "index": 0}),
            ));
            records.push(stream_event(json!({
                "type": "message_delta",
                "delta": {"stop_reason": null, "stop_sequence": null},
                "usage": {"input_tokens": 10, "output_tokens": 20},
            })));
            records.push(stream_event(json!({"type": "message_stop"})));
            records.push(json!({
                "type": "result", "subtype": "error_during_execution", "is_error": true,
                "terminal_reason": "aborted_streaming", "stop_reason": null, "result": null,
                "errors": ["[ede_diagnostic] result_type=user"], "uuid": "u-result",
                "begun_message_ids": [format!("msg_{m}")], "result_index": 0, "num_turns": 1,
            }));
            return records;
        }
        let stop = if blocks
            .iter()
            .any(|block| matches!(block, PlannedBlock::Tool { .. }))
        {
            "tool_use"
        } else {
            "end_turn"
        };
        records.push(stream_event(json!({
            "type": "message_delta",
            "delta": {"stop_reason": stop, "stop_sequence": null},
            "usage": {"input_tokens": 10, "output_tokens": 20},
        })));
        records.push(stream_event(json!({"type": "message_stop"})));
        for block in blocks {
            if let PlannedBlock::Tool {
                id,
                result,
                is_error,
                ..
            } = block
            {
                records.push(tool_result(id, result, *is_error, &time(&mut step)));
            }
        }
    }
    records.push(json!({
        "type": "result", "subtype": "success", "is_error": false,
        "terminal_reason": "completed", "stop_reason": "end_turn", "result": "done",
        "uuid": "u-result", "begun_message_ids": [], "result_index": 0, "num_turns": 1,
        "permission_denials": [], "usage": {"input_tokens": 10, "output_tokens": 20},
    }));
    records
}

// ---------------------------------------------------------------------------
// The fold the UI does: `MessageCompleted` and `ToolCallUpdated` replace what
// the same id already holds.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Folded {
    /// Message ids in the order they first appeared.
    order: Vec<String>,
    messages: HashMap<String, FoldedMessage>,
    runs: usize,
    settled: usize,
    aborted_settles: usize,
    /// The (message id, block index) pairs a `BlockStarted` named.
    started: HashSet<(String, usize)>,
    text_deltas: HashMap<(String, usize), String>,
    arg_deltas: HashMap<(String, usize), String>,
    call_statuses: HashMap<String, Vec<ToolStatus>>,
    completed: usize,
}

#[derive(Default)]
struct FoldedMessage {
    role: Option<Role>,
    blocks: BTreeMap<usize, Block>,
    stopped: bool,
    error: Option<String>,
    stop_reason: Option<StopReason>,
}

impl Folded {
    fn fold(events: &[HarnessEvent]) -> Self {
        let mut folded = Self::default();
        for event in events {
            folded.apply(event);
        }
        folded
    }

    fn apply(&mut self, event: &HarnessEvent) {
        match event {
            HarnessEvent::RunStarted => self.runs += 1,
            HarnessEvent::MessageStarted { message_id, role } => {
                self.entry(message_id).role = Some(*role);
            }
            HarnessEvent::BlockStarted {
                message_id,
                index,
                block,
            } => {
                self.started.insert((message_id.clone(), *index));
                if let Block::ToolCall(call) = block {
                    self.call_statuses
                        .entry(call.id.clone())
                        .or_default()
                        .push(call.status);
                }
                self.entry(message_id).blocks.insert(*index, block.clone());
            }
            HarnessEvent::BlockDelta {
                message_id,
                index,
                kind,
                delta,
            } => {
                let key = (message_id.clone(), *index);
                match kind {
                    DeltaKind::Text => self.text_deltas.entry(key).or_default().push_str(delta),
                    DeltaKind::ToolArgs => self.arg_deltas.entry(key).or_default().push_str(delta),
                    DeltaKind::Thinking => {}
                }
            }
            HarnessEvent::MessageCompleted { message } => {
                self.completed += 1;
                let entry = self.entry(&message.id);
                entry.role = Some(message.role);
                entry.stopped = message.stopped;
                entry.error = message.error.clone();
                entry.stop_reason = message.usage.as_ref().and_then(|usage| usage.stop_reason);
                entry.blocks = message
                    .blocks
                    .iter()
                    .enumerate()
                    .map(|(index, block)| (index, block.clone()))
                    .collect();
            }
            HarnessEvent::ToolCallUpdated { call } => {
                self.call_statuses
                    .entry(call.id.clone())
                    .or_default()
                    .push(call.status);
                for message in self.messages.values_mut() {
                    for block in message.blocks.values_mut() {
                        if let Block::ToolCall(existing) = block
                            && existing.id == call.id
                        {
                            **existing = (**call).clone();
                        }
                    }
                }
            }
            HarnessEvent::RunSettled { aborted } => {
                self.settled += 1;
                if *aborted {
                    self.aborted_settles += 1;
                }
            }
            _ => {}
        }
    }

    fn entry(&mut self, id: &str) -> &mut FoldedMessage {
        if !self.messages.contains_key(id) {
            self.order.push(id.to_string());
            self.messages
                .insert(id.to_string(), FoldedMessage::default());
        }
        self.messages.get_mut(id).expect("an entry just inserted")
    }

    fn message(&self, id: &str) -> Option<&FoldedMessage> {
        self.messages.get(id)
    }

    /// Why the folded conversation cannot be one the stream described, if it
    /// cannot be.
    fn inconsistent(&self) -> Result<(), String> {
        for key in self.text_deltas.keys().chain(self.arg_deltas.keys()) {
            if !self.started.contains(key) {
                return Err(format!("a delta for {key:?} has no block to land in"));
            }
        }
        let mut calls: HashMap<&str, usize> = HashMap::new();
        for message in self.messages.values() {
            let indexes: Vec<usize> = message.blocks.keys().copied().collect();
            for (position, index) in indexes.iter().enumerate() {
                if *index != position {
                    return Err(format!("the blocks have a hole at {index}"));
                }
            }
            for block in message.blocks.values() {
                if let Block::ToolCall(call) = block {
                    *calls.entry(call.id.as_str()).or_default() += 1;
                }
            }
        }
        if let Some((id, count)) = calls.into_iter().find(|(_, count)| *count > 1) {
            return Err(format!("the call {id} is shown {count} times"));
        }
        for (id, statuses) in &self.call_statuses {
            if statuses.first() != Some(&ToolStatus::Pending) {
                return Err(format!("the call {id} never streamed as pending"));
            }
            if !matches!(
                statuses.last(),
                Some(ToolStatus::Done) | Some(ToolStatus::Failed)
            ) {
                return Err(format!("the call {id} ended {:?}", statuses.last()));
            }
        }
        Ok(())
    }
}

fn mapped(records: impl IntoIterator<Item = Value>) -> Vec<HarnessEvent> {
    let mut mapper = EventMapper::default();
    records
        .into_iter()
        .flat_map(|record| mapper.map(record, 0))
        .collect()
}

proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(48))]

    /// A whole turn folds to exactly the conversation it describes: the
    /// prompt, one message per model message with the blocks it streamed, the
    /// tool calls finished with their results, and the run settled.
    #[test]
    fn any_recorded_turn_folds_to_the_conversation_it_describes(turn in planned_turn()) {
        let folded = Folded::fold(&mapped(records(&turn)));
        prop_assert_eq!(folded.inconsistent(), Ok(()));

        prop_assert_eq!(folded.runs, 1, "one turn starts one run");
        prop_assert_eq!(folded.settled, 1, "one turn settles once");
        prop_assert_eq!(folded.aborted_settles, usize::from(turn.aborted));

        let prompt = folded.message("u-prompt").expect("the prompt");
        prop_assert_eq!(prompt.role, Some(Role::User));
        prop_assert_eq!(prompt.blocks.len(), 1);
        prop_assert_eq!(
            prompt.blocks.values().next(),
            Some(&Block::Text { text: turn.prompt.clone() })
        );
        prop_assert_eq!(folded.order.len(), turn.streamed() + 1);

        for (m, blocks) in turn.messages.iter().enumerate().take(turn.streamed()) {
            let id = format!("msg_{m}");
            let message = folded.message(&id).expect("the model message");
            prop_assert_eq!(message.role, Some(Role::Assistant));
            prop_assert_eq!(message.blocks.len(), blocks.len());
            for (index, planned) in blocks.iter().enumerate() {
                let shown = &message.blocks[&index];
                match (planned, shown) {
                    (PlannedBlock::Thinking(text), Block::Thinking { text: shown }) => {
                        prop_assert_eq!(shown, text);
                    }
                    (PlannedBlock::Text(text), Block::Text { text: shown }) => {
                        prop_assert_eq!(shown, text);
                        prop_assert_eq!(
                            folded.text_deltas.get(&(id.clone(), index)).map(String::as_str),
                            Some(text.as_str()),
                            "the streamed text was lost",
                        );
                    }
                    (
                        PlannedBlock::Tool { id: call_id, name, path, result, is_error },
                        Block::ToolCall(call),
                    ) => {
                        prop_assert_eq!(&call.id, call_id);
                        prop_assert_eq!(&call.name, name);
                        prop_assert_eq!(
                            call.status,
                            if *is_error { ToolStatus::Failed } else { ToolStatus::Done },
                        );
                        prop_assert_eq!(
                            call.subject.as_deref(),
                            (name == "Read").then_some(path.as_str()),
                        );
                        let streamed = folded
                            .arg_deltas
                            .get(&(id.clone(), index))
                            .cloned()
                            .unwrap_or_default();
                        let streamed: Value = serde_json::from_str(&streamed)
                            .expect("the argument fragments make JSON");
                        prop_assert_eq!(streamed, tool_input(path));
                        let output = match (&call.output, name.as_str()) {
                            (Some(ToolOutput::Text { text }), "Read") => text.clone(),
                            (Some(ToolOutput::Shell { text, exit_code }), "Bash") => {
                                prop_assert_eq!(*exit_code, None);
                                text.clone()
                            }
                            (other, _) => return Err(TestCaseError::fail(format!("unexpected output {other:?}"))),
                        };
                        prop_assert_eq!(&output, result);
                        prop_assert_eq!(
                            folded.call_statuses.get(call_id).cloned().unwrap_or_default(),
                            vec![ToolStatus::Pending, ToolStatus::Running, call.status],
                        );
                    }
                    (planned, shown) => {
                        return Err(TestCaseError::fail(format!("planned {planned:?} became {shown:?}")));
                    }
                }
            }
            let stop = if turn.aborted {
                StopReason::Aborted
            } else if blocks.iter().any(|block| matches!(block, PlannedBlock::Tool { .. })) {
                StopReason::ToolUse
            } else {
                StopReason::Finished
            };
            prop_assert_eq!(message.stop_reason, Some(stop));
            prop_assert_eq!(message.stopped, turn.aborted);
        }
    }

    /// Any prefix of a recorded transcript folds without a hole. A cut-off
    /// stream is what an abort, a killed process or a window closing on a
    /// running turn leaves behind.
    #[test]
    fn any_prefix_of_a_recording_folds_consistently(cut in 0usize..=255) {
        for transcript in [
            "stream_text.jsonl",
            "tool_read.jsonl",
            "resume.jsonl",
            "interrupt.jsonl",
        ] {
            let records = fixture(transcript);
            let cut = cut * records.len() / 255;
            let folded = Folded::fold(&mapped(records.into_iter().take(cut)));
            prop_assert!(folded.settled <= 1, "{transcript}: settled more than once");
            prop_assert!(folded.runs <= 1, "{transcript}: started more than once");
            if folded.settled > 0 {
                prop_assert_eq!(folded.inconsistent(), Ok(()), "{}", transcript);
            } else {
                // A prefix can end before a call's result: then the call is
                // still running and that is all the stream said.
                let unfinished = folded.call_statuses.values().any(|statuses| {
                    !matches!(statuses.last(), Some(ToolStatus::Done) | Some(ToolStatus::Failed))
                });
                if !unfinished {
                    prop_assert_eq!(folded.inconsistent(), Ok(()), "{}", transcript);
                }
            }
        }
    }
}

#[test]
fn the_prefix_property_has_recordings_to_cut() {
    for transcript in [
        "stream_text.jsonl",
        "tool_read.jsonl",
        "resume.jsonl",
        "interrupt.jsonl",
    ] {
        let records: Vec<Value> = fixture(transcript);
        assert!(records.len() > 8, "{transcript} is too short to cut");
    }
}
