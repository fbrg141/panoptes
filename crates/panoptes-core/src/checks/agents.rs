//! Reads agent instruction files for the commands they tell agents to run.
//!
//! `AGENTS.md`, `CLAUDE.md` and the files in `.cursor/rules/` at the
//! repository root are read. Every inline code span, and every line of a
//! fenced block, that starts with a known runner becomes an
//! [`Trigger::AgentsTold`] finding. A code span keeps the clause right after
//! it as its note when that clause says when to run it.

use std::fs;
use std::path::{Path, PathBuf};

use crate::checks::normalize_command;
use crate::model::{CheckFinding, CheckScanner, SourceRef, Trigger};

/// The words a command must start with to count as one an agent is told to
/// run.
const RUNNERS: [&str; 14] = [
    "sh", "bash", "cargo", "npm", "npx", "pnpm", "yarn", "bun", "make", "pytest", "go", "node",
    "uv", "python",
];

/// The words a note clause starts with.
const NOTE_WORDS: [&str; 7] = ["when", "after", "before", "if", "whenever", "once", "until"];

/// The agent-docs scanner.
pub struct AgentDocs;

impl CheckScanner for AgentDocs {
    fn scan(&self, repo: &Path) -> Vec<CheckFinding> {
        let mut findings: Vec<CheckFinding> = doc_files(repo)
            .into_iter()
            .filter_map(|file| {
                let text = fs::read_to_string(repo.join(&file)).ok()?;
                Some(scan_text(&file, &text))
            })
            .flatten()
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

/// The instruction files to read, relative to `repo`. `CLAUDE.md` is left
/// out when it is the same file as `AGENTS.md` or has the same content, so
/// its commands are not counted twice.
fn doc_files(repo: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let agents = repo.join("AGENTS.md");
    let claude = repo.join("CLAUDE.md");
    if agents.is_file() {
        files.push(PathBuf::from("AGENTS.md"));
    }
    if claude.is_file() && !same_doc(&agents, &claude) {
        files.push(PathBuf::from("CLAUDE.md"));
    }
    let rules = Path::new(".cursor").join("rules");
    if let Ok(entries) = fs::read_dir(repo.join(&rules)) {
        let mut names: Vec<_> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .map(|entry| rules.join(entry.file_name()))
            .collect();
        names.sort();
        files.extend(names);
    }
    files
}

/// Whether two files resolve to the same file or hold the same text.
fn same_doc(a: &Path, b: &Path) -> bool {
    if !a.is_file() {
        return false;
    }
    let same_target = match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    same_target || matches!((fs::read(a), fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// Every finding in one file's text.
fn scan_text(file: &Path, text: &str) -> Vec<CheckFinding> {
    let lines: Vec<&str> = text.lines().collect();
    let mut findings = Vec::new();
    let mut prose_start = 0;
    let mut index = 0;
    while index < lines.len() {
        let Some(fence) = fence_marker(lines[index]) else {
            index += 1;
            continue;
        };
        scan_prose(file, &lines[prose_start..index], prose_start, &mut findings);
        index += 1;
        while index < lines.len() && !closes_fence(lines[index], fence) {
            if let Some(command) = fenced_command(lines[index]) {
                findings.push(finding(file, command, index, None));
            }
            index += 1;
        }
        index += 1;
        prose_start = index.min(lines.len());
    }
    scan_prose(file, &lines[prose_start..], prose_start, &mut findings);
    findings
}

/// The fence a line opens (its run of backticks or tildes), if it opens one.
fn fence_marker(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    ['`', '~'].into_iter().find_map(|ch| {
        let run = trimmed.len() - trimmed.trim_start_matches(ch).len();
        (run >= 3).then(|| &trimmed[..run])
    })
}

/// Whether `line` closes a block opened by `fence`.
fn closes_fence(line: &str, fence: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with(fence) && trimmed.chars().all(|ch| fence.starts_with(ch))
}

/// The command on a fenced line, with a `$ ` prompt removed, when it starts
/// with a known runner.
fn fenced_command(line: &str) -> Option<String> {
    let line = line.trim();
    let line = line.strip_prefix("$ ").unwrap_or(line);
    starts_with_runner(line).then(|| line.to_string())
}

/// Finds the code spans in a run of prose lines; `first` is the 0-based
/// index of the run's first line in the file.
fn scan_prose(file: &Path, lines: &[&str], first: usize, findings: &mut Vec<CheckFinding>) {
    let mut text = String::new();
    let mut starts = Vec::new();
    for line in lines {
        starts.push(text.len());
        text.push_str(line);
        text.push('\n');
    }
    let line_of = |offset: usize| first + starts.partition_point(|&start| start <= offset) - 1;
    let mut pos = 0;
    while let Some(found) = text[pos..].find('`') {
        let open = pos + found;
        let body = open + backtick_run(&text[open..]);
        let marker = &text[open..body];
        let Some(close) = find_closing(&text, body, marker) else {
            pos = body;
            continue;
        };
        let span = &text[body..close];
        pos = close + marker.len();
        let mut span_lines = span.lines();
        span_lines.next();
        if span_lines.any(|line| line.trim().is_empty()) {
            continue;
        }
        let command = span.split_whitespace().collect::<Vec<_>>().join(" ");
        if starts_with_runner(&command) {
            let note = note_after(&text[pos..]);
            findings.push(finding(file, command, line_of(open), note));
        }
    }
}

/// The length of the run of backticks `text` starts with.
fn backtick_run(text: &str) -> usize {
    text.len() - text.trim_start_matches('`').len()
}

/// Where the backtick run equal to `marker` that closes a span starting at
/// `from` begins.
fn find_closing(text: &str, from: usize, marker: &str) -> Option<usize> {
    let mut pos = from;
    while let Some(found) = text[pos..].find('`') {
        let at = pos + found;
        let run = backtick_run(&text[at..]);
        if run == marker.len() {
            return Some(at);
        }
        pos = at + run;
    }
    None
}

/// The clause right after a code span, when it starts with a word that says
/// when to run the command: up to the next `,`, `;` or `.` (or a blank
/// line), with line breaks joined by spaces.
fn note_after(rest: &str) -> Option<String> {
    let rest = rest.trim_start();
    let first = rest.split(|ch: char| !ch.is_alphanumeric()).next()?;
    if !NOTE_WORDS.contains(&first) {
        return None;
    }
    let end = rest.find([',', ';', '.']).unwrap_or(rest.len());
    let end = rest[..end].find("\n\n").unwrap_or(end);
    Some(rest[..end].split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Whether a command's first word is a known runner.
fn starts_with_runner(command: &str) -> bool {
    command
        .split_whitespace()
        .next()
        .is_some_and(|word| RUNNERS.contains(&word))
}

/// An `AgentsTold` finding on the 0-based line `index` of `file`.
fn finding(file: &Path, command: String, index: usize, note: Option<String>) -> CheckFinding {
    CheckFinding {
        command: normalize_command(&command),
        trigger: Trigger::AgentsTold,
        source: SourceRef {
            file: file.to_path_buf(),
            line: Some(index as u32 + 1),
            note,
        },
        label: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_fixtures as fixtures;

    fn expected(name: &str) -> Vec<CheckFinding> {
        let path = fixtures::fixtures_dir()
            .join("findings")
            .join(format!("{name}.json"));
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        serde_json::from_value(json["agents"].clone()).unwrap()
    }

    fn scan_dir(files: &[(&str, &str)]) -> Vec<CheckFinding> {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        AgentDocs.scan(dir.path())
    }

    fn told(file: &str, line: u32, command: &str, note: Option<&str>) -> CheckFinding {
        CheckFinding {
            command: command.to_string(),
            trigger: Trigger::AgentsTold,
            source: SourceRef {
                file: PathBuf::from(file),
                line: Some(line),
                note: note.map(str::to_string),
            },
            label: None,
        }
    }

    #[test]
    fn every_fixture_repo_gives_its_expected_findings() {
        for name in ["panoptes", "node-husky", "python-precommit", "empty"] {
            assert_eq!(
                AgentDocs.scan(&fixtures::repo(name)),
                expected(name),
                "{name}"
            );
        }
    }

    #[test]
    fn a_span_across_a_line_break_starts_on_its_first_line() {
        let text = "Intro\n\nRun `cargo test\n--workspace` after\nyou edit, then rest.\n";
        assert_eq!(
            scan_dir(&[("AGENTS.md", text)]),
            vec![told(
                "AGENTS.md",
                3,
                "cargo test --workspace",
                Some("after you edit")
            )]
        );
    }

    #[test]
    fn fenced_lines_drop_the_prompt_and_get_no_note() {
        let text = "```bash\n$ make lint\necho hi\n  npm test when ready.\n```\nAfter `ls` once.\n";
        assert_eq!(
            scan_dir(&[("AGENTS.md", text)]),
            vec![
                told("AGENTS.md", 2, "make lint", None),
                told("AGENTS.md", 4, "npm test when ready.", None),
            ]
        );
    }

    #[test]
    fn spans_that_do_not_start_with_a_runner_are_ignored() {
        let text =
            "See `scripts/check.sh`, `pi --mode rpc` and `Cargo.lock` before `go vet ./...`.\n";
        assert_eq!(
            scan_dir(&[("AGENTS.md", text)]),
            vec![told("AGENTS.md", 1, "go vet ./...", None)]
        );
    }

    #[test]
    fn a_claude_md_linked_to_or_copying_agents_md_is_read_once() {
        let text = "Run `cargo test` if in doubt.\n";
        assert_eq!(
            scan_dir(&[("AGENTS.md", text), ("CLAUDE.md", text)]).len(),
            1
        );
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("AGENTS.md"), text).unwrap();
        std::os::unix::fs::symlink("AGENTS.md", dir.path().join("CLAUDE.md")).unwrap();
        assert_eq!(
            AgentDocs.scan(dir.path()),
            vec![told("AGENTS.md", 1, "cargo test", Some("if in doubt"))]
        );
    }

    #[test]
    fn cursor_rules_and_a_distinct_claude_md_are_read() {
        let found = scan_dir(&[
            ("CLAUDE.md", "Use `uv run pytest`.\n"),
            (
                ".cursor/rules/style.mdc",
                "---\n---\nRun `npx eslint .` before a commit.\n",
            ),
            (".cursor/rules/a.md", "`bun test`\n"),
        ]);
        assert_eq!(
            found,
            vec![
                told(".cursor/rules/a.md", 1, "bun test", None),
                told(
                    ".cursor/rules/style.mdc",
                    3,
                    "npx eslint .",
                    Some("before a commit")
                ),
                told("CLAUDE.md", 1, "uv run pytest", None),
            ]
        );
    }
}
