//! What a Claude Code tool call does, and what it produced.

use panoptes_harness::{FileEdit, ToolCall, ToolKind, ToolOutput, ToolStatus};
use serde_json::Value;

use super::content::{images, result_text, truncate, truncate_start};

/// A tool call with Claude Code's tool names spelled out neutrally, so the UI
/// can show it without knowing them. The call is pending until the model's
/// `assistant` record says the arguments are final. Its edits come from the
/// arguments, which already say what the call will change.
pub fn tool_call(id: &str, name: &str, input: Value) -> ToolCall {
    let arg = |key: &str| input[key].as_str().map(str::to_string);
    let (kind, subject, edits) = match name {
        "Read" | "LS" | "NotebookRead" => (ToolKind::Read, file_of(&input), Vec::new()),
        "Grep" | "Glob" | "ToolSearch" | "WebSearch" => {
            (ToolKind::Search, arg("pattern"), Vec::new())
        }
        "Bash" | "BashOutput" | "KillShell" => (ToolKind::Execute, arg("command"), Vec::new()),
        "Edit" => (ToolKind::Edit, file_of(&input), edit_changes(&input)),
        "Write" => {
            let edits = match (file_of(&input), arg("content")) {
                (Some(path), Some(new_text)) => vec![FileEdit {
                    path,
                    old_text: None,
                    new_text,
                }],
                _ => Vec::new(),
            };
            (ToolKind::Edit, file_of(&input), edits)
        }
        "MultiEdit" => (ToolKind::Edit, file_of(&input), edit_changes(&input)),
        "NotebookEdit" => {
            let path = arg("notebook_path");
            let edits = match (path.clone(), arg("new_source")) {
                (Some(path), Some(new_text)) => vec![FileEdit {
                    path,
                    old_text: None,
                    new_text,
                }],
                _ => Vec::new(),
            };
            (ToolKind::Edit, path, edits)
        }
        _ => {
            let first = input
                .as_object()
                .and_then(|object| object.values().find_map(Value::as_str))
                .map(str::to_string);
            (ToolKind::Other, first, Vec::new())
        }
    };
    ToolCall {
        id: id.to_string(),
        name: name.to_string(),
        kind,
        subject: subject.map(|subject| subject.lines().next().unwrap_or_default().to_string()),
        input,
        status: ToolStatus::Pending,
        output: (!edits.is_empty()).then_some(ToolOutput::Edits { edits, text: None }),
        images: Vec::new(),
        started_at: None,
        ended_at: None,
    }
}

/// The file a call acts on. Claude Code names it `file_path` for most tools
/// and `notebook_path` for notebooks.
fn file_of(input: &Value) -> Option<String> {
    ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|key| input[key].as_str().map(str::to_string))
}

/// The replacements an editing call makes. `Edit` carries one, `MultiEdit` a
/// list under `edits`.
fn edit_changes(input: &Value) -> Vec<FileEdit> {
    let Some(path) = file_of(input) else {
        return Vec::new();
    };
    let list = match &input["edits"] {
        Value::Array(list) => list.clone(),
        _ => vec![input.clone()],
    };
    list.iter()
        .filter_map(|edit| {
            Some(FileEdit {
                path: path.clone(),
                old_text: Some(edit["old_string"].as_str()?.to_string()),
                new_text: edit["new_string"].as_str()?.to_string(),
            })
        })
        .collect()
}

/// Puts a tool result on its call. Claude Code answers a call with `content`
/// (a string or blocks) and `is_error`, which is also how a call the user's
/// own permission settings denied comes back: there is no approval to wait
/// for, so the call simply failed.
pub fn set_result(call: &mut ToolCall, content: &Value, is_error: bool) {
    let text = result_text(content);
    call.images = images(content);
    call.status = if is_error {
        ToolStatus::Failed
    } else {
        ToolStatus::Done
    };
    call.output = match call.kind {
        ToolKind::Execute => Some(shell_output(text)),
        ToolKind::Edit => {
            let text = truncate(text);
            let edits = match call.output.take() {
                Some(ToolOutput::Edits { edits, .. }) => edits,
                _ => Vec::new(),
            };
            Some(ToolOutput::Edits {
                edits,
                text: (!text.is_empty()).then_some(text),
            })
        }
        _ => Some(ToolOutput::Text {
            text: truncate(text),
        }),
    };
}

/// A command's output. Claude Code reports its exit status inside the text
/// rather than as a field, so the exit code stays unknown.
fn shell_output(text: String) -> ToolOutput {
    ToolOutput::Shell {
        text: truncate_start(text),
        exit_code: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tool_names_become_neutral_kinds_and_subjects() {
        let read = tool_call("t1", "Read", json!({"file_path": "/code/main.rs"}));
        assert_eq!(read.kind, ToolKind::Read);
        assert_eq!(read.subject.as_deref(), Some("/code/main.rs"));

        let bash = tool_call("t2", "Bash", json!({"command": "make test\necho done"}));
        assert_eq!(bash.kind, ToolKind::Execute);
        assert_eq!(bash.subject.as_deref(), Some("make test"));

        let grep = tool_call("t3", "Grep", json!({"pattern": "fn main"}));
        assert_eq!(grep.kind, ToolKind::Search);
        assert_eq!(grep.subject.as_deref(), Some("fn main"));

        let task = tool_call("t4", "Task", json!({"description": "look around"}));
        assert_eq!(task.kind, ToolKind::Other);
        assert_eq!(task.subject.as_deref(), Some("look around"));

        let streamed = tool_call("t5", "Read", json!({}));
        assert_eq!(streamed.input, json!({}));
        assert_eq!(streamed.status, ToolStatus::Pending);
    }

    #[test]
    fn an_edit_carries_its_changes_before_it_runs() {
        let call = tool_call(
            "t1",
            "Edit",
            json!({"file_path": "/a.rs", "old_string": "one", "new_string": "two"}),
        );
        assert_eq!(
            call.output,
            Some(ToolOutput::Edits {
                edits: vec![FileEdit {
                    path: "/a.rs".into(),
                    old_text: Some("one".into()),
                    new_text: "two".into(),
                }],
                text: None,
            })
        );

        let write = tool_call(
            "t2",
            "Write",
            json!({"file_path": "/b.rs", "content": "new file\n"}),
        );
        assert_eq!(
            write.output,
            Some(ToolOutput::Edits {
                edits: vec![FileEdit {
                    path: "/b.rs".into(),
                    old_text: None,
                    new_text: "new file\n".into(),
                }],
                text: None,
            })
        );

        let multi = tool_call(
            "t3",
            "MultiEdit",
            json!({"file_path": "/c.rs", "edits": [
                {"old_string": "a", "new_string": "b"},
                {"old_string": "c", "new_string": "d"},
            ]}),
        );
        match multi.output {
            Some(ToolOutput::Edits { edits, .. }) => assert_eq!(edits.len(), 2),
            other => panic!("expected edits, got {other:?}"),
        }
    }

    #[test]
    fn a_result_finishes_the_call_and_keeps_its_edits() {
        let mut call = tool_call(
            "t1",
            "Edit",
            json!({"file_path": "/a.rs", "old_string": "one", "new_string": "two"}),
        );
        set_result(&mut call, &json!("updated /a.rs"), false);
        assert_eq!(call.status, ToolStatus::Done);
        assert_eq!(
            call.output,
            Some(ToolOutput::Edits {
                edits: vec![FileEdit {
                    path: "/a.rs".into(),
                    old_text: Some("one".into()),
                    new_text: "two".into(),
                }],
                text: Some("updated /a.rs".into()),
            })
        );

        let mut call = tool_call("t2", "Read", json!({"file_path": "/a.rs"}));
        set_result(&mut call, &json!("denied"), true);
        assert_eq!(call.status, ToolStatus::Failed);
        assert_eq!(
            call.output,
            Some(ToolOutput::Text {
                text: "denied".into()
            })
        );

        let mut call = tool_call("t3", "Bash", json!({"command": "make"}));
        set_result(
            &mut call,
            &json!([{"type": "text", "text": "building\nbroken"}]),
            true,
        );
        assert_eq!(
            call.output,
            Some(ToolOutput::Shell {
                text: "building\nbroken".into(),
                exit_code: None,
            })
        );
    }
}
