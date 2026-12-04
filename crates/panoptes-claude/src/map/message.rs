//! One Claude Code message or record as neutral values.

use panoptes_harness::{Block, StopReason, Usage};
use serde_json::Value;

use super::content::text_of;
use super::tools::tool_call;

/// Unix milliseconds of the ISO-8601 UTC time Claude Code stamps on its
/// records and session rows, `2026-01-01T00:00:00.140Z`.
pub fn iso_millis(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let mut time = time.splitn(3, ':');
    let hours: i64 = time.next()?.parse().ok()?;
    let minutes: i64 = time.next()?.parse().ok()?;
    let seconds: f64 = time.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970-01-01 in the proleptic Gregorian calendar.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some((days * 86_400 + hours * 3_600 + minutes * 60) * 1000 + (seconds * 1000.0).round() as i64)
}

/// What a message's `content` holds as neutral blocks, in the order Claude
/// Code sent them. A tool result is not a block: it belongs to the call it
/// answers, which the caller folds in.
pub fn blocks(content: &Value) -> Vec<Block> {
    let Some(blocks) = content.as_array() else {
        return text_of(content)
            .map(|text| vec![Block::Text { text }])
            .unwrap_or_default();
    };
    blocks
        .iter()
        .filter_map(|block| match block["type"].as_str()? {
            "text" => Some(Block::Text {
                text: block["text"].as_str().unwrap_or_default().to_string(),
            }),
            "thinking" => Some(Block::Thinking {
                text: block["thinking"].as_str().unwrap_or_default().to_string(),
            }),
            "tool_use" => Some(Block::ToolCall(Box::new(tool_call(
                block["id"].as_str()?,
                block["name"].as_str()?,
                block["input"].clone(),
            )))),
            "image" => Some(Block::Image {
                mime_type: block["source"]["media_type"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                data: block["source"]["data"].as_str().map(str::to_string),
            }),
            _ => None,
        })
        .collect()
}

/// The neutral word for a stop reason Claude Code reports, if it has one.
///
/// The value arrives in the stream's `message_delta` record and on the session
/// file's rows; an `assistant` record always says `null` there.
pub fn stop_reason(value: &Value) -> Option<StopReason> {
    match value.as_str()? {
        "end_turn" => Some(StopReason::Finished),
        "tool_use" => Some(StopReason::ToolUse),
        "max_tokens" => Some(StopReason::MaxTokens),
        _ => None,
    }
}

/// What one model call used, from the `usage` object Claude Code puts on the
/// message. The cost stays `None`: Claude Code prices a whole process, not a
/// single call.
pub fn usage(message: &Value, ended_at: Option<i64>, stop: Option<StopReason>) -> Usage {
    let tokens = &message["usage"];
    let count = |key: &str| tokens[key].as_u64().unwrap_or(0);
    Usage {
        model: message["model"].as_str().map(str::to_string),
        provider: Some("anthropic".to_string()),
        input_tokens: count("input_tokens"),
        output_tokens: count("output_tokens"),
        cache_read_tokens: count("cache_read_input_tokens"),
        cache_write_tokens: count("cache_creation_input_tokens"),
        cost: None,
        stop_reason: stop,
        ended_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_time_becomes_unix_milliseconds() {
        assert_eq!(
            iso_millis("2026-01-01T00:00:00.140Z"),
            Some(1_767_225_600_140)
        );
        assert_eq!(iso_millis("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(iso_millis("2026-01-01T00:00:00.140"), None);
        assert_eq!(iso_millis("not a time"), None);
        assert_eq!(iso_millis("2026-13-01T00:00:00.000Z"), None);
    }

    #[test]
    fn a_stop_reason_with_no_neutral_word_is_none() {
        assert_eq!(
            stop_reason(&serde_json::json!("end_turn")),
            Some(StopReason::Finished)
        );
        assert_eq!(
            stop_reason(&serde_json::json!("tool_use")),
            Some(StopReason::ToolUse)
        );
        assert_eq!(
            stop_reason(&serde_json::json!("max_tokens")),
            Some(StopReason::MaxTokens)
        );
        assert_eq!(stop_reason(&serde_json::json!(null)), None);
        assert_eq!(stop_reason(&serde_json::json!("something_new")), None);
    }

    #[test]
    fn usage_reads_the_token_counts_claude_writes() {
        let message = serde_json::json!({
            "model": "claude-test-model",
            "usage": {
                "input_tokens": 10,
                "cache_creation_input_tokens": 3,
                "cache_read_input_tokens": 4,
                "output_tokens": 20
            }
        });
        let usage = usage(&message, Some(7), Some(StopReason::ToolUse));
        assert_eq!(usage.model.as_deref(), Some("claude-test-model"));
        assert_eq!(usage.provider.as_deref(), Some("anthropic"));
        assert_eq!(
            (
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_read_tokens,
                usage.cache_write_tokens
            ),
            (10, 20, 4, 3)
        );
        assert_eq!(usage.cost, None);
        assert_eq!(usage.stop_reason, Some(StopReason::ToolUse));
        assert_eq!(usage.ended_at, Some(7));
    }
}
