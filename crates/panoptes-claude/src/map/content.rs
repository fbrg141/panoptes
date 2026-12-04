//! Text and images out of the record shapes Claude Code writes.

use panoptes_harness::ToolImage;
use serde_json::Value;

/// Tool output beyond this many bytes is cut for display.
pub const MAX_OUTPUT: usize = 64 * 1024;

/// Cuts long text for display, keeping its start.
pub fn truncate(mut text: String) -> String {
    if text.len() > MAX_OUTPUT {
        let mut cut = MAX_OUTPUT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n… (output truncated)");
    }
    text
}

/// Cuts long command output for display, keeping its end: that is where a
/// failing command says what went wrong.
pub fn truncate_start(text: String) -> String {
    if text.len() <= MAX_OUTPUT {
        return text;
    }
    let mut cut = text.len() - MAX_OUTPUT;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    format!("… (earlier output truncated)\n{}", &text[cut..])
}

/// The text a message's `content` holds, which is a string for a plain prompt
/// or a block array for anything newer.
pub fn text_of(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => {
            let text = blocks
                .iter()
                .filter(|block| block["type"] == "text")
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

/// The joined text of a tool result's `content`, which is a string for most
/// tools or a block array for one that answers with several parts.
pub fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The images among content blocks, as Claude Code writes a content block:
/// `{"type": "image", "source": {"type": "base64", "media_type": …,
/// "data": …}}`. Kept whole: they are not text to cut.
pub fn images(content: &Value) -> Vec<ToolImage> {
    content
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|block| block["type"] == "image")
                .filter_map(|block| {
                    Some(ToolImage {
                        mime_type: block["source"]["media_type"].as_str()?.to_string(),
                        data: block["source"]["data"].as_str()?.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}
