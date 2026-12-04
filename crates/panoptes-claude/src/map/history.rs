//! Reading a Claude Code session file into the neutral conversation.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::Context;
use panoptes_harness::{Block, Message, Role, ToolStatus};
use serde_json::Value;

use super::content::text_of;
use super::live::INTERRUPT_MARKER;
use super::message::{blocks, iso_millis, stop_reason, usage};
use super::tools::set_result;

/// The rows of a session file, in the order Claude Code wrote them. A missing
/// file is an empty conversation: a session that has not run a turn yet has
/// written nothing.
pub fn rows(path: &Path) -> anyhow::Result<Vec<Value>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).with_context(|| format!("Could not read {}", path.display()));
        }
    };
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut rows = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // The file is append-only and being written while it is read, so its
        // last line can be half a record.
        let Ok(row) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        rows.push(row);
    }
    Ok(rows)
}

/// The conversation one session file holds, oldest first.
///
/// Assistant output spans several rows that share one `message.id` (one row
/// per content block), so the rows are grouped by it: a message keeps the id
/// it streamed under, and a reloaded window shows what it already had. Rows
/// with no place in the conversation (attachments, prompt snapshots, request
/// blobs, subagent sidechains) are skipped.
///
/// `in_flight` says whether the session is in the middle of a turn: a call
/// with no result row is then still running, and only a settled session's
/// unanswered call failed.
pub fn history(rows: &[Value], in_flight: bool) -> Vec<Message> {
    let mut messages: Vec<Message> = Vec::new();
    let mut by_api: HashMap<String, usize> = HashMap::new();
    for row in rows {
        if row["isSidechain"].as_bool().unwrap_or(false) {
            continue;
        }
        match row["type"].as_str().unwrap_or_default() {
            "assistant" => assistant_row(row, &mut messages, &mut by_api),
            "user" => user_row(row, &mut messages),
            _ => {}
        }
    }
    if !in_flight {
        finish_calls(&mut messages);
    }
    messages
}

fn assistant_row(row: &Value, messages: &mut Vec<Message>, by_api: &mut HashMap<String, usize>) {
    let message = &row["message"];
    let Some(id) = message["id"]
        .as_str()
        .or_else(|| row["uuid"].as_str())
        .map(str::to_string)
    else {
        return;
    };
    let timestamp = row["timestamp"].as_str().and_then(iso_millis);
    let stop = stop_reason(&message["stop_reason"]);
    let row_blocks = blocks(&message["content"]);
    if row_blocks.is_empty() {
        return;
    }
    let index = row["apiBlockIndex"].as_u64().map(|index| index as usize);
    match by_api.get(&id) {
        Some(&at) => {
            let existing = &mut messages[at];
            for block in row_blocks {
                place(&mut existing.blocks, index, block);
            }
            start_calls(existing, timestamp);
            existing.usage = Some(Box::new(usage(message, timestamp, stop)));
            existing.timestamp = existing.timestamp.or(timestamp);
        }
        None => {
            let mut assembled = Vec::new();
            for block in row_blocks {
                place(&mut assembled, index, block);
            }
            by_api.insert(id.clone(), messages.len());
            let mut assembled_message = Message {
                id,
                role: Role::Assistant,
                blocks: assembled,
                timestamp,
                error: None,
                stopped: false,
                usage: Some(Box::new(usage(message, timestamp, stop))),
            };
            start_calls(&mut assembled_message, timestamp);
            messages.push(assembled_message);
        }
    }
}

/// Puts the block a row holds at its content index. A row whose index is not
/// known (older files) appends.
fn place(target: &mut Vec<Block>, index: Option<usize>, block: Block) {
    match index {
        Some(index) => {
            while target.len() < index {
                target.push(Block::Text {
                    text: String::new(),
                });
            }
            if index < target.len() {
                target[index] = block;
            } else {
                target.push(block);
            }
        }
        None => target.push(block),
    }
}

/// A row's tool call starts when the row is written: the model has finished
/// writing the arguments and Claude Code runs the call next. Its result row
/// finishes it, and one without a result stays running until
/// [`finish_calls`] sees the file has no result at all.
fn start_calls(message: &mut Message, timestamp: Option<i64>) {
    for block in message.blocks.iter_mut() {
        if let Block::ToolCall(call) = block {
            call.status = ToolStatus::Running;
            call.started_at = call.started_at.or(timestamp);
        }
    }
}

/// A user row is a prompt, a tool result, or the interrupt marker. A tool
/// result belongs to the call it names, so it is folded in rather than shown
/// as a message.
fn user_row(row: &Value, messages: &mut Vec<Message>) {
    let content = &row["message"]["content"];
    let ended_at = row["timestamp"].as_str().and_then(iso_millis);
    for block in content.as_array().into_iter().flatten() {
        if block["type"] != "tool_result" {
            continue;
        }
        let Some(id) = block["tool_use_id"].as_str() else {
            continue;
        };
        let is_error = block["is_error"].as_bool().unwrap_or(false);
        for message in messages.iter_mut() {
            for existing in message.blocks.iter_mut() {
                if let Block::ToolCall(call) = existing
                    && call.id == id
                {
                    set_result(call, &block["content"], is_error);
                    call.ended_at = ended_at;
                }
            }
        }
    }
    let message_blocks = blocks(content);
    if message_blocks.is_empty() {
        return;
    }
    if text_of(content).is_some_and(|text| text.trim() == INTERRUPT_MARKER) {
        if let Some(last) = messages
            .iter_mut()
            .rev()
            .find(|message| message.role == Role::Assistant)
        {
            last.stopped = true;
        }
        return;
    }
    let Some(uuid) = row["uuid"].as_str() else {
        return;
    };
    let message = Message {
        id: uuid.to_string(),
        role: Role::User,
        blocks: message_blocks,
        timestamp: ended_at,
        error: None,
        stopped: false,
        usage: None,
    };
    match messages.iter_mut().find(|known| known.id == message.id) {
        Some(existing) => *existing = message,
        None => messages.push(message),
    }
}

/// A call with no result in the whole file never finished: the run that
/// started it settled without an answer.
fn finish_calls(messages: &mut [Message]) {
    for message in messages.iter_mut() {
        for block in message.blocks.iter_mut() {
            if let Block::ToolCall(call) = block
                && matches!(call.status, ToolStatus::Pending | ToolStatus::Running)
            {
                call.status = ToolStatus::Failed;
            }
        }
    }
}
