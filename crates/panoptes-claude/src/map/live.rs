//! Claude Code's stream records as neutral harness events.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use panoptes_harness::{
    Block, DeltaKind, HarnessEvent, Message, NoticeLevel, Role, StopReason, ToolCall, ToolStatus,
    Usage,
};
use serde_json::Value;

use super::content::text_of;
use super::message::{blocks, iso_millis, stop_reason, usage};
use super::tools::{set_result, tool_call};

/// The text Claude Code writes when the user interrupts a run. It is the
/// harness's own marker for the abort, which the neutral model already says
/// with `Message::stopped` and `RunSettled { aborted: true }`, so the marker
/// is not a message of its own.
pub(crate) const INTERRUPT_MARKER: &str = "[Request interrupted by user]";

/// What kind of block a streaming index holds, so the per-block `assistant`
/// record can find the block it finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Text,
    Thinking,
    Tool,
}

/// One assistant message as it streams. Claude Code sends the blocks in
/// order, then one `assistant` record per block with that block's final
/// content, so the message is assembled here and only ever replaced whole.
#[derive(Default)]
struct Live {
    blocks: BTreeMap<usize, Block>,
    started: Vec<(usize, BlockKind)>,
    filled: BTreeSet<usize>,
    /// When the message's first record was written, and when its last one was:
    /// a message starts with its first block and the model call ends with the
    /// last.
    timestamp: Option<i64>,
    ended: Option<i64>,
    /// The latest usage the message reported, and the stop reason once the
    /// `message_delta` record says it: the per-block records leave it null.
    usage: Option<Box<Usage>>,
    stopped: bool,
    calls: Vec<String>,
}

impl Live {
    /// The index the per-block `assistant` record for `kind` finishes: the
    /// first block of that kind still waiting for its final content.
    fn next_index(&mut self, kind: BlockKind) -> usize {
        if let Some(&(index, _)) = self
            .started
            .iter()
            .find(|(index, started)| *started == kind && !self.filled.contains(index))
        {
            return index;
        }
        let index = self.next_index_for();
        self.started.push((index, kind));
        index
    }

    fn next_index_for(&self) -> usize {
        self.blocks.keys().next_back().map_or(0, |index| index + 1)
    }

    fn index_of_call(&self, call_id: &str) -> Option<usize> {
        self.blocks.iter().find_map(|(index, block)| match block {
            Block::ToolCall(call) if call.id == call_id => Some(*index),
            _ => None,
        })
    }
}

/// Turns Claude Code's stream records into harness events.
///
/// Ids are stable between the stream and the session file, so a reloaded
/// window keeps the messages it already showed: an assistant message keeps
/// the `message.id` Claude Code groups its blocks under, and a user message
/// keeps the record `uuid` its session row has.
#[derive(Default)]
pub struct EventMapper {
    /// The run's assistant messages, by message id.
    messages: HashMap<String, Live>,
    /// The message the stream is inside.
    current: Option<String>,
    /// Tool calls that have not finished, by id.
    calls: HashMap<String, ToolCall>,
    /// Whether a run is in flight, shared with the session so a prompt can be
    /// refused while the CLI is still working on the last one.
    running: Arc<AtomicBool>,
}

impl EventMapper {
    /// A mapper that reports the run it is in through `running`: `true` from
    /// the turn's start until the turn settles.
    pub fn new(running: Arc<AtomicBool>) -> Self {
        Self {
            running,
            ..Self::default()
        }
    }

    /// Whether a run is in flight.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// `now` is when the record arrived, Unix milliseconds, for the rare
    /// record that carries no time of its own.
    pub fn map(&mut self, record: Value, now: i64) -> Vec<HarnessEvent> {
        if record["parent_tool_use_id"].is_string() {
            // A subagent's stream: only observed, never shown as this
            // session's conversation.
            return Vec::new();
        }
        match record["type"].as_str().unwrap_or_default() {
            "system" => self.system(&record),
            "stream_event" => self.stream(&record["event"], now),
            "assistant" => self.assistant(&record, now),
            "user" => self.user(&record, now),
            "result" => self.result(&record, now),
            // A request from the CLI is a dialog it wants the host to answer.
            // The only one recorded is none at all: headless, Claude Code
            // denies rather than asking. Answering an unrecorded one would
            // invent a protocol, and waiting for one would hang the turn, so
            // the user is told what is blocking instead.
            "control_request" => {
                let subtype = record["request"]["subtype"].as_str().unwrap_or("unknown");
                vec![HarnessEvent::Notice {
                    level: NoticeLevel::Warning,
                    text: format!(
                        "Claude Code asked for something Panoptes cannot answer ({subtype})"
                    ),
                }]
            }
            // Everything else Claude Code writes on this stream is its own
            // bookkeeping (hooks, rate limits, command lists, prompt
            // snapshots) and has no neutral meaning.
            _ => Vec::new(),
        }
    }

    /// `system/init` is written before every turn, not once per process, so
    /// it marks the turn's start.
    fn system(&mut self, record: &Value) -> Vec<HarnessEvent> {
        match record["subtype"].as_str() {
            Some("init") => {
                self.running.store(true, Ordering::Relaxed);
                vec![HarnessEvent::RunStarted]
            }
            _ => Vec::new(),
        }
    }

    fn stream(&mut self, event: &Value, now: i64) -> Vec<HarnessEvent> {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                let message = &event["message"];
                let Some(id) = message["id"].as_str() else {
                    return Vec::new();
                };
                let fresh = !self.messages.contains_key(id);
                let live = self.messages.entry(id.to_string()).or_default();
                live.usage = Some(Box::new(usage(message, None, None)));
                self.current = Some(id.to_string());
                if fresh {
                    vec![HarnessEvent::MessageStarted {
                        message_id: id.to_string(),
                        role: Role::Assistant,
                    }]
                } else {
                    Vec::new()
                }
            }
            "content_block_start" => self.block_start(event),
            "content_block_delta" => self.block_delta(event),
            "message_delta" => self.message_delta(event, now),
            // `content_block_stop`, `message_stop` and anything newer than the
            // recordings carry nothing: the `assistant` record and the
            // `message_delta` already said what the block and the message are.
            _ => Vec::new(),
        }
    }

    fn block_start(&mut self, event: &Value) -> Vec<HarnessEvent> {
        let Some(message_id) = self.current.clone() else {
            return Vec::new();
        };
        let index = event["index"].as_u64().unwrap_or(0) as usize;
        let content = &event["content_block"];
        let (block, kind) = match content["type"].as_str().unwrap_or_default() {
            "thinking" => (
                Block::Thinking {
                    text: content["thinking"].as_str().unwrap_or_default().to_string(),
                },
                BlockKind::Thinking,
            ),
            "text" => (
                Block::Text {
                    text: content["text"].as_str().unwrap_or_default().to_string(),
                },
                BlockKind::Text,
            ),
            "tool_use" => {
                let Some(id) = content["id"].as_str() else {
                    return Vec::new();
                };
                let call = tool_call(
                    id,
                    content["name"].as_str().unwrap_or_default(),
                    content["input"].clone(),
                );
                self.calls.insert(id.to_string(), call.clone());
                (Block::ToolCall(Box::new(call)), BlockKind::Tool)
            }
            // A redacted or server-side block has no neutral form.
            _ => return Vec::new(),
        };
        let live = self.messages.entry(message_id.clone()).or_default();
        live.blocks.insert(index, block.clone());
        if !live.started.iter().any(|(started, _)| *started == index) {
            live.started.push((index, kind));
        }
        if let Block::ToolCall(call) = &block
            && !live.calls.iter().any(|known| known == &call.id)
        {
            live.calls.push(call.id.clone());
        }
        vec![HarnessEvent::BlockStarted {
            message_id,
            index,
            block,
        }]
    }

    fn block_delta(&mut self, event: &Value) -> Vec<HarnessEvent> {
        let Some(message_id) = self.current.clone() else {
            return Vec::new();
        };
        let index = event["index"].as_u64().unwrap_or(0) as usize;
        let delta = &event["delta"];
        let (kind, text) = match delta["type"].as_str().unwrap_or_default() {
            "text_delta" => (DeltaKind::Text, delta["text"].as_str()),
            "thinking_delta" => (DeltaKind::Thinking, delta["thinking"].as_str()),
            "input_json_delta" => (DeltaKind::ToolArgs, delta["partial_json"].as_str()),
            // A thinking block's signature is not text to show. Anything newer
            // than the recordings is left out rather than guessed at.
            _ => return Vec::new(),
        };
        let Some(text) = text else {
            return Vec::new();
        };
        vec![HarnessEvent::BlockDelta {
            message_id,
            index,
            kind,
            delta: text.to_string(),
        }]
    }

    /// The `message_delta` record closes the model's message: it is the one
    /// record that carries the real stop reason and the final usage.
    fn message_delta(&mut self, event: &Value, now: i64) -> Vec<HarnessEvent> {
        let Some(message_id) = self.current.clone() else {
            return Vec::new();
        };
        let stop = stop_reason(&event["delta"]["stop_reason"]);
        let tokens = &event["usage"];
        let ended_at = self
            .messages
            .get(&message_id)
            .and_then(|live| live.ended)
            .or(Some(now));
        let live = self.messages.entry(message_id.clone()).or_default();
        let mut final_usage = live
            .usage
            .take()
            .unwrap_or_else(|| Box::new(usage(&Value::Null, None, None)));
        if tokens.is_object() {
            let count = |key: &str| tokens[key].as_u64().unwrap_or(0);
            final_usage.input_tokens = count("input_tokens");
            final_usage.output_tokens = count("output_tokens");
            final_usage.cache_read_tokens = count("cache_read_input_tokens");
            final_usage.cache_write_tokens = count("cache_creation_input_tokens");
        }
        final_usage.stop_reason = stop;
        final_usage.ended_at = ended_at;
        live.usage = Some(final_usage);
        self.message_of(&message_id)
            .map(|message| vec![HarnessEvent::MessageCompleted { message }])
            .unwrap_or_default()
    }

    /// One `assistant` record holds one content block's final form. Its
    /// siblings share the message id, so the message is extended rather than
    /// replaced.
    fn assistant(&mut self, record: &Value, now: i64) -> Vec<HarnessEvent> {
        let message = &record["message"];
        let Some(id) = message["id"]
            .as_str()
            .or_else(|| record["uuid"].as_str())
            .map(str::to_string)
        else {
            return Vec::new();
        };
        let timestamp = record["timestamp"]
            .as_str()
            .and_then(iso_millis)
            .or(Some(now));
        let aborted = record["aborted"].as_bool().unwrap_or(false);
        let final_blocks = blocks(&message["content"]);
        let live = self.messages.entry(id.clone()).or_default();
        live.timestamp.get_or_insert(timestamp.unwrap_or(now));
        live.ended = timestamp.or(Some(now));
        if aborted {
            live.stopped = true;
        }
        let mut events = Vec::new();
        for block in final_blocks {
            match block {
                Block::ToolCall(call) => {
                    // The record's arguments are the final ones: the model has
                    // stopped writing them, so the call runs from here.
                    let mut call = *call;
                    call.status = ToolStatus::Running;
                    call.started_at = call.started_at.or(timestamp);
                    self.calls.insert(call.id.clone(), call.clone());
                    let index = live
                        .index_of_call(&call.id)
                        .unwrap_or_else(|| live.next_index_for());
                    live.blocks
                        .insert(index, Block::ToolCall(Box::new(call.clone())));
                    if !live.calls.iter().any(|known| known == &call.id) {
                        live.calls.push(call.id.clone());
                    }
                    events.push(HarnessEvent::ToolCallUpdated {
                        call: Box::new(call),
                    });
                }
                block => {
                    let kind = match block {
                        Block::Thinking { .. } => BlockKind::Thinking,
                        _ => BlockKind::Text,
                    };
                    let index = live.next_index(kind);
                    live.blocks.insert(index, block);
                    live.filled.insert(index);
                }
            }
        }
        live.usage = Some(Box::new(usage(
            message,
            live.ended,
            live.usage.as_ref().and_then(|usage| usage.stop_reason),
        )));
        if let Some(message) = self.message_of(&id) {
            events.insert(0, HarnessEvent::MessageCompleted { message });
        }
        self.current = Some(id);
        events
    }

    /// A `user` record is either the prompt the CLI echoed back, a tool
    /// result, or the interrupt marker.
    fn user(&mut self, record: &Value, now: i64) -> Vec<HarnessEvent> {
        let content = &record["message"]["content"];
        let mut events = Vec::new();
        let ended_at = record["timestamp"]
            .as_str()
            .and_then(iso_millis)
            .or(Some(now));
        for block in content.as_array().into_iter().flatten() {
            if block["type"] != "tool_result" {
                continue;
            }
            let Some(id) = block["tool_use_id"].as_str() else {
                continue;
            };
            let Some(mut call) = self.calls.remove(id) else {
                continue;
            };
            set_result(
                &mut call,
                &block["content"],
                block["is_error"].as_bool().unwrap_or(false),
            );
            call.ended_at = ended_at;
            events.push(HarnessEvent::ToolCallUpdated {
                call: Box::new(call),
            });
        }
        let message_blocks = blocks(content);
        let marker = text_of(content).is_some_and(|text| text.trim() == INTERRUPT_MARKER);
        if marker {
            events.extend(self.stop_current());
        } else if !message_blocks.is_empty()
            && let Some(uuid) = record["uuid"].as_str()
        {
            events.push(HarnessEvent::MessageCompleted {
                message: Message {
                    id: uuid.to_string(),
                    role: Role::User,
                    blocks: message_blocks,
                    timestamp: record["timestamp"].as_str().and_then(iso_millis),
                    error: None,
                    stopped: false,
                    usage: None,
                },
            });
        }
        events
    }

    /// The `result` record ends a turn. Its `subtype` says nothing reliable: a
    /// `success` carried `is_error: true` after a failed login. The terminal
    /// reason and that flag decide.
    fn result(&mut self, record: &Value, now: i64) -> Vec<HarnessEvent> {
        let aborted = record["terminal_reason"].as_str() == Some("aborted_streaming");
        let failed = record["is_error"].as_bool().unwrap_or(false);
        let mut events = Vec::new();
        if aborted {
            events.extend(self.stop_current());
        } else if failed {
            events.extend(self.fail_current(record, now));
        }
        events.extend(self.finish_calls(now));
        self.messages.clear();
        self.current = None;
        self.running.store(false, Ordering::Relaxed);
        events.push(HarnessEvent::RunSettled { aborted });
        events
    }

    /// Marks the message streaming now as stopped by the user.
    fn stop_current(&mut self) -> Vec<HarnessEvent> {
        let Some(id) = self.current.clone() else {
            return Vec::new();
        };
        let Some(mut message) = self.message_of(&id) else {
            return Vec::new();
        };
        message.stopped = true;
        if let Some(usage) = message.usage.as_mut() {
            usage.stop_reason.get_or_insert(StopReason::Aborted);
        }
        if let Some(live) = self.messages.get_mut(&id) {
            live.stopped = true;
        }
        vec![HarnessEvent::MessageCompleted { message }]
    }

    /// A run that failed says why on the message it was writing, which is
    /// what makes the session's status Failed.
    fn fail_current(&mut self, record: &Value, now: i64) -> Vec<HarnessEvent> {
        let reason = error_text(record);
        let Some(id) = self
            .current
            .clone()
            .or_else(|| {
                record["begun_message_ids"]
                    .as_array()
                    .and_then(|ids| ids.last())
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| record["uuid"].as_str().map(str::to_string))
        else {
            return Vec::new();
        };
        let mut message = self.message_of(&id).unwrap_or_else(|| {
            self.messages.entry(id.clone()).or_default();
            Message {
                id: id.clone(),
                role: Role::Assistant,
                blocks: Vec::new(),
                timestamp: Some(now),
                error: None,
                stopped: false,
                usage: None,
            }
        });
        message.error = Some(reason);
        if let Some(usage) = message.usage.as_mut() {
            usage.stop_reason.get_or_insert(StopReason::Error);
        }
        if let Some(live) = self.messages.get_mut(&id) {
            live.timestamp.get_or_insert(now);
            live.usage = message.usage.clone();
        }
        self.current = Some(id);
        vec![HarnessEvent::MessageCompleted { message }]
    }

    /// A run that has settled runs nothing any more. A call Claude Code never
    /// answered failed: it was aborted, denied, or lost with the process.
    fn finish_calls(&mut self, now: i64) -> Vec<HarnessEvent> {
        let mut calls: Vec<ToolCall> = self.calls.drain().map(|(_, call)| call).collect();
        calls.sort_by_key(|call| call.started_at);
        calls
            .into_iter()
            .map(|mut call| {
                call.status = ToolStatus::Failed;
                call.ended_at = call.ended_at.or(Some(now));
                HarnessEvent::ToolCallUpdated {
                    call: Box::new(call),
                }
            })
            .collect()
    }

    /// The message as it stands, with the calls it holds at their latest
    /// state so the block and the `ToolCallUpdated` never disagree.
    fn message_of(&self, id: &str) -> Option<Message> {
        let live = self.messages.get(id)?;
        if live.blocks.is_empty() {
            return None;
        }
        let blocks = live
            .blocks
            .values()
            .map(|block| match block {
                Block::ToolCall(call) => Block::ToolCall(Box::new(
                    self.calls
                        .get(&call.id)
                        .cloned()
                        .unwrap_or_else(|| (**call).clone()),
                )),
                other => other.clone(),
            })
            .collect();
        Some(Message {
            id: id.to_string(),
            role: Role::Assistant,
            blocks,
            timestamp: live.timestamp,
            error: None,
            stopped: live.stopped,
            usage: live.usage.clone(),
        })
    }
}

/// Why a `result` record says the run failed.
fn error_text(record: &Value) -> String {
    let listed = record["errors"]
        .as_array()
        .map(|errors| {
            errors
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_default();
    if !listed.is_empty() {
        return listed;
    }
    match record["result"].as_str() {
        Some(result) if !result.trim().is_empty() => result.to_string(),
        _ => format!(
            "The request failed ({})",
            record["terminal_reason"].as_str().unwrap_or("unknown")
        ),
    }
}
