//! Reads CI workflows for the commands they run.
//!
//! Only the small part of YAML a workflow needs is read, line by line: the
//! events under `on:` and every step's `run:` (a single line, or a `|` or
//! `>` block whose end is found by indentation) with the step's `name:`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::checks::normalize_command;
use crate::model::{CheckFinding, CheckScanner, SourceRef, Trigger};

/// Commands that install tools rather than check anything.
const SETUP_COMMANDS: [&str; 13] = [
    "pip install",
    "npm ci",
    "npm install",
    "pnpm install",
    "yarn install",
    "bun install",
    "apt-get",
    "brew install",
    "cargo install",
    "uv sync",
    "poetry install",
    "bundle install",
    "go mod download",
];

/// Scans `.github/workflows/*.yml` and `*.yaml` for the commands each step
/// runs, as `Ci` and `Scheduled` findings.
pub struct CiWorkflows;

impl CheckScanner for CiWorkflows {
    fn scan(&self, repo: &Path) -> Vec<CheckFinding> {
        let mut findings: Vec<CheckFinding> = workflow_files(repo)
            .into_iter()
            .flat_map(|relative| {
                let text = fs::read_to_string(repo.join(&relative)).unwrap_or_default();
                scan_workflow(&relative, &text)
            })
            .collect();
        findings.sort_by(|a, b| {
            (&a.source.file, a.source.line, &a.command, a.trigger).cmp(&(
                &b.source.file,
                b.source.line,
                &b.command,
                b.trigger,
            ))
        });
        findings
    }
}

/// The workflow files, relative to `repo`, sorted.
fn workflow_files(repo: &Path) -> Vec<PathBuf> {
    let dir = Path::new(".github/workflows");
    let Ok(entries) = fs::read_dir(repo.join(dir)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yml" | "yaml")
            )
        })
        .filter_map(|path| path.file_name().map(|name| dir.join(name)))
        .collect();
    files.sort();
    files
}

/// The findings of one workflow file.
fn scan_workflow(file: &Path, text: &str) -> Vec<CheckFinding> {
    let lines: Vec<&str> = text.lines().collect();
    let triggers = triggers(&events(&lines));
    if triggers.is_empty() {
        return Vec::new();
    }
    let mut findings = Vec::new();
    for step in steps(&lines) {
        for (line, command) in step.runs.iter().filter(|(_, c)| !is_setup(c)) {
            for trigger in &triggers {
                findings.push(CheckFinding {
                    command: command.clone(),
                    trigger: *trigger,
                    source: SourceRef {
                        file: file.to_path_buf(),
                        line: Some(*line),
                        note: None,
                    },
                    label: step.name.clone(),
                });
            }
        }
    }
    findings
}

/// The triggers a workflow's events give.
fn triggers(events: &[String]) -> Vec<Trigger> {
    let has = |name: &str| events.iter().any(|event| event == name);
    let mut triggers = Vec::new();
    if has("push") || has("pull_request") {
        triggers.push(Trigger::Ci);
    }
    if has("schedule") {
        triggers.push(Trigger::Scheduled);
    }
    triggers
}

/// The event names under the top-level `on:` key, in any of its forms.
fn events(lines: &[&str]) -> Vec<String> {
    let Some(index) = lines.iter().position(|line| on_value(line).is_some()) else {
        return Vec::new();
    };
    let inline = strip_comment(on_value(lines[index]).unwrap_or_default());
    if !inline.is_empty() {
        return inline
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
            .map(|event| unquote(event).to_string())
            .filter(|event| !event.is_empty())
            .collect();
    }
    let mut events = Vec::new();
    let mut child_indent = None;
    for line in lines[index + 1..]
        .iter()
        .filter(|l| !is_blank_or_comment(l))
    {
        let indent = indent_of(line);
        if indent == 0 {
            break;
        }
        if *child_indent.get_or_insert(indent) == indent {
            let item = line.trim().trim_start_matches("- ");
            events.push(unquote(item.split(':').next().unwrap_or_default()).to_string());
        }
    }
    events
}

/// The value after a top-level `on:` key, when `line` is one.
fn on_value(line: &str) -> Option<&str> {
    ["on:", "\"on\":", "'on':"]
        .iter()
        .find_map(|key| line.strip_prefix(key))
        .map(str::trim)
}

/// One step in a job: its `name:` and the commands its `run:` gives.
struct Step {
    /// The column the step's keys start at.
    indent: usize,
    name: Option<String>,
    runs: Vec<(u32, String)>,
}

/// Every list item that has a `run:` key, in file order.
fn steps(lines: &[&str]) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut current: Option<Step> = None;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if is_blank_or_comment(line) {
            continue;
        }
        let indent = indent_of(line);
        let open = current.as_ref().map(|step| step.indent);
        if open.is_some_and(|keys| indent < keys) && !line.trim_start().starts_with("- ") {
            steps.extend(current.take());
            continue;
        }
        let mut content = line.trim_start();
        if let Some(rest) = content.strip_prefix("- ") {
            if open.is_some_and(|keys| indent >= keys) {
                continue;
            }
            steps.extend(current.take());
            content = rest.trim_start();
            current = Some(Step {
                indent: line.len() - content.len(),
                name: None,
                runs: Vec::new(),
            });
        } else if open != Some(indent) {
            continue;
        }
        let Some(step) = current.as_mut() else {
            continue;
        };
        if let Some(value) = content.strip_prefix("name:") {
            step.name = Some(unquote(strip_comment(value.trim())).to_string());
        } else if let Some(value) = content.strip_prefix("run:").map(str::trim) {
            if value.starts_with('|') || value.starts_with('>') {
                let end = block_end(lines, index, step.indent);
                let first_line = index as u32 + 1;
                let folded = value.starts_with('>');
                step.runs
                    .extend(block_commands(&lines[index..end], first_line, folded));
                index = end;
            } else {
                let command = normalize_command(unquote(strip_comment(value)));
                if !command.is_empty() {
                    step.runs.push((index as u32, command));
                }
            }
        }
    }
    steps.extend(current);
    steps
}

/// The index just past a block scalar that starts at `start` under a key at
/// `key_indent`: the first non-blank line not indented deeper.
fn block_end(lines: &[&str], start: usize, key_indent: usize) -> usize {
    lines[start..]
        .iter()
        .position(|line| !line.trim().is_empty() && indent_of(line) <= key_indent)
        .map_or(lines.len(), |offset| start + offset)
}

/// The commands in a block's lines, the first numbered `first_line`. A
/// trailing backslash joins the next line; a folded (`>`) block joins every
/// line up to a blank one. Each command keeps its first line's number.
fn block_commands(block: &[&str], first_line: u32, folded: bool) -> Vec<(u32, String)> {
    let mut commands = Vec::new();
    let mut pending: Option<(u32, String)> = None;
    for (offset, raw) in block.iter().enumerate() {
        let text = raw.trim();
        if text.is_empty() || text.starts_with('#') {
            if folded && text.is_empty() {
                commands.extend(pending.take());
            }
            continue;
        }
        let (line, mut joined) = pending
            .take()
            .unwrap_or((first_line + offset as u32, String::new()));
        joined.push(' ');
        joined.push_str(text.trim_end_matches('\\'));
        if text.ends_with('\\') || folded {
            pending = Some((line, joined));
        } else {
            commands.push((line, joined));
        }
    }
    commands.extend(pending);
    commands
        .into_iter()
        .map(|(line, command)| (line, normalize_command(&command)))
        .filter(|(_, command)| !command.is_empty())
        .collect()
}

/// Whether a command only installs tools.
fn is_setup(command: &str) -> bool {
    let command = command.strip_prefix("sudo ").unwrap_or(command);
    SETUP_COMMANDS.iter().any(|setup| {
        command
            .strip_prefix(setup)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}

/// A scalar without its trailing ` # comment`.
fn strip_comment(value: &str) -> &str {
    let value = value.trim();
    for quote in ['"', '\''] {
        if let Some(rest) = value.strip_prefix(quote) {
            return rest.find(quote).map_or(value, |end| &value[..end + 2]);
        }
    }
    value.split(" #").next().unwrap_or_default().trim()
}

/// A scalar without the quotes around it.
fn unquote(value: &str) -> &str {
    let value = value.trim();
    ['"', '\'']
        .iter()
        .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(value)
}

/// Whether a line holds nothing but whitespace or a comment.
fn is_blank_or_comment(line: &str) -> bool {
    let text = line.trim();
    text.is_empty() || text.starts_with('#')
}

/// The number of leading spaces.
fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_harness::fixtures::{fixtures_dir, repo};

    fn expected(name: &str) -> Vec<CheckFinding> {
        let path = fixtures_dir().join(format!("findings/{name}.json"));
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        serde_json::from_value(value["ci"].clone()).unwrap()
    }

    fn scan_text(file: &str, text: &str) -> Vec<CheckFinding> {
        let dir = tempfile::tempdir().unwrap();
        let workflows = dir.path().join(".github/workflows");
        fs::create_dir_all(&workflows).unwrap();
        fs::write(workflows.join(file), text).unwrap();
        CiWorkflows.scan(dir.path())
    }

    fn summary(findings: &[CheckFinding]) -> Vec<(u32, String, Trigger)> {
        findings
            .iter()
            .map(|f| (f.source.line.unwrap(), f.command.clone(), f.trigger))
            .collect()
    }

    const STEPS: &str = "jobs:\n  a:\n    steps:\n      - run: make test\n";

    #[test]
    fn every_fixture_repo_gives_its_expected_findings() {
        for name in ["panoptes", "node-husky", "python-precommit", "empty"] {
            assert_eq!(CiWorkflows.scan(&repo(name)), expected(name), "{name}");
        }
    }

    #[test]
    fn inline_on_forms_are_read() {
        let want = [(5, "make test".to_string(), Trigger::Ci)];
        let list = scan_text("a.yml", &format!("on: [push, pull_request]\n{STEPS}"));
        assert_eq!(summary(&list), want);
        let single = scan_text("a.yml", &format!("on: push\n{STEPS}"));
        assert_eq!(summary(&single), want);
        assert!(scan_text("a.yml", &format!("on: release\n{STEPS}")).is_empty());
    }

    #[test]
    fn a_schedule_only_workflow_is_only_scheduled() {
        let on = "on:\n  schedule:\n    - cron: '0 0 * * *'\n";
        let findings = scan_text("nightly.yml", &format!("{on}{STEPS}"));
        assert_eq!(
            summary(&findings),
            [(7, "make test".into(), Trigger::Scheduled)]
        );
    }

    #[test]
    fn a_dispatch_only_workflow_gives_nothing() {
        let on = "on:\n  workflow_dispatch:\n";
        assert!(scan_text("manual.yml", &format!("{on}{STEPS}")).is_empty());
    }

    #[test]
    fn setup_commands_are_skipped_and_step_names_become_labels() {
        let text = "on: push\njobs:\n  a:\n    name: Job\n    steps:\n      - name: Install\n        run: |\n          npm ci\n          sudo apt-get install -y jq\n          # a comment\n\n          npm test\n      - run: pip install ruff\n";
        let findings = scan_text("ci.yml", text);
        assert_eq!(summary(&findings), [(12, "npm test".into(), Trigger::Ci)]);
        assert_eq!(findings[0].label.as_deref(), Some("Install"));
    }

    #[test]
    fn folded_blocks_and_backslashes_join_lines() {
        let text = "on: pull_request\njobs:\n  a:\n    steps:\n      - run: >\n          cargo clippy\n          --workspace\n      - run: |\n          cargo test \\\n            --all\n          cargo doc\n";
        let findings = scan_text("ci.yml", text);
        assert_eq!(
            summary(&findings),
            [
                (6, "cargo clippy --workspace".into(), Trigger::Ci),
                (9, "cargo test --all".into(), Trigger::Ci),
                (11, "cargo doc".into(), Trigger::Ci),
            ]
        );
        assert_eq!(findings[0].label, None);
    }

    #[test]
    fn yaml_extension_is_read_and_other_files_are_not() {
        let text = "on: push\njobs:\n  a:\n    steps:\n      - name: \"Lint\"\n        run: \"ruff check\" # fast\n";
        let findings = scan_text("lint.yaml", text);
        assert_eq!(summary(&findings), [(6, "ruff check".into(), Trigger::Ci)]);
        assert_eq!(findings[0].label.as_deref(), Some("Lint"));
        assert_eq!(
            findings[0].source.file,
            Path::new(".github/workflows/lint.yaml")
        );
        assert!(scan_text("notes.txt", text).is_empty());
    }
}
