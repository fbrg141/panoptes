//! Reads shell scripts into the commands they run.
//!
//! Only scripts that are a plain list of commands are read: anything with
//! control flow the reader would have to interpret (functions, blocks,
//! loops, `case`, heredocs, multi-line quotes) gives `None`, so the board
//! keeps the call instead of guessing. Calls to other local scripts are
//! followed, up to [`MAX_DEPTH`] scripts deep.

use std::fs;
use std::path::{Path, PathBuf};

use crate::checks::normalize_command;
use crate::model::{ScriptReader, ScriptStep};

/// How many scripts deep calls are followed, the first script included. It
/// also stops a script that calls itself.
pub const MAX_DEPTH: usize = 3;

/// Lines whose first word is one of these are skipped: they set the script
/// up, talk to the user, test a condition or are `if` keywords.
const SKIPPED_WORDS: [&str; 19] = [
    "set", "echo", "printf", "cd", "unset", "export", "trap", "exit", "return", "true", ":", "[",
    "[[", "test", "if", "then", "elif", "else", "fi",
];

/// A command that starts with one of these makes the script more than a
/// plain list of commands.
const CONTROL_WORDS: [&str; 8] = [
    "case", "esac", "for", "while", "until", "do", "done", "function",
];

/// The [`ScriptReader`] that reads scripts from the repository on disk.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShellScripts;

impl ScriptReader for ShellScripts {
    fn steps(&self, repo: &Path, script: &Path) -> Option<Vec<ScriptStep>> {
        read_script(repo, script, 1)
    }
}

/// The steps of `script`, read at `depth` (1 for the first script).
fn read_script(repo: &Path, script: &Path, depth: usize) -> Option<Vec<ScriptStep>> {
    let text = fs::read_to_string(repo.join(script)).ok()?;
    let mut steps = Vec::new();
    for (line, command) in commands(&text)? {
        let Some(target) = local_call(&command) else {
            steps.push(step(command, script, line));
            continue;
        };
        let nested = (depth < MAX_DEPTH && repo.join(&target).is_file())
            .then(|| read_script(repo, &target, depth + 1))
            .flatten();
        match nested {
            Some(nested) => steps.extend(nested),
            None => steps.push(step(format!("sh {}", target.display()), script, line)),
        }
    }
    Some(steps)
}

fn step(command: String, file: &Path, line: u32) -> ScriptStep {
    ScriptStep {
        command,
        file: file.to_path_buf(),
        line,
    }
}

/// Every command line of a script with its 1-based line number, normalized,
/// or `None` when the script is not a plain list of commands. A line ending
/// in `\` continues on the next and counts as the line it starts on.
fn commands(text: &str) -> Option<Vec<(u32, String)>> {
    let mut commands = Vec::new();
    let mut pending: Option<(u32, String)> = None;
    for (index, raw) in text.lines().enumerate() {
        let (start, mut joined) = pending.take().unwrap_or((index as u32 + 1, String::new()));
        joined.push_str(raw);
        let (code, plain) = scan_line(&joined)?;
        if let Some(head) = code.strip_suffix('\\') {
            pending = Some((start, format!("{head} ")));
            continue;
        }
        if !is_plain(&plain) {
            return None;
        }
        if !is_skipped(code) {
            commands.push((start, normalize_command(code)));
        }
    }
    pending.is_none().then_some(commands)
}

/// Splits a line into its code (without a trailing comment, trimmed) and
/// that code with everything inside quotes removed. `None` when a quote is
/// still open at the end of the line.
fn scan_line(line: &str) -> Option<(&str, String)> {
    let mut plain = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut end = line.len();
    let mut previous = ' ';
    for (at, ch) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(open) = quote {
            if ch == open {
                quote = None;
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '#' && previous.is_whitespace() {
            end = at;
            break;
        } else {
            plain.push(ch);
        }
        previous = ch;
    }
    quote.is_none().then(|| (line[..end].trim(), plain))
}

/// Whether the unquoted text of a line keeps the script a plain list: no
/// heredoc, function, brace or parenthesis block, and no loop or `case`.
fn is_plain(plain: &str) -> bool {
    if plain.contains("<<") || plain.contains("()") {
        return false;
    }
    let block = plain.split_whitespace().any(|word| {
        word.ends_with('{') || word.starts_with('}') || word.starts_with('(') || word == ")"
    });
    let control = plain
        .split([';', '&', '|'])
        .filter_map(|command| command.split_whitespace().next())
        .any(|word| CONTROL_WORDS.contains(&word));
    !block && !control
}

/// Whether a line runs nothing worth listing: blank, a comment, a skipped
/// word or a variable assignment.
fn is_skipped(code: &str) -> bool {
    let mut words = code.split_whitespace();
    let first = match words.next() {
        Some("exec") => words.next(),
        first => first,
    };
    first.is_none_or(|word| SKIPPED_WORDS.contains(&word) || is_assignment(word))
}

/// Whether a word is `NAME=...`.
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// The repository-relative script a normalized command calls (`sh x`,
/// `bash x`, `./x`), or `None` when it calls no local script.
fn local_call(command: &str) -> Option<PathBuf> {
    let mut words = command.split_whitespace();
    let target = match words.next()? {
        "sh" | "bash" => words.next().filter(|word| !word.starts_with('-'))?,
        first => first.strip_prefix("./")?,
    };
    let target = target.strip_prefix("./").unwrap_or(target);
    (!target.is_empty()).then(|| PathBuf::from(target))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use panoptes_fixtures as fixtures;

    use super::*;

    type Row = (String, String, u32);

    #[test]
    fn every_fixture_script_reads_as_expected() {
        for name in ["empty", "node-husky", "panoptes", "python-precommit"] {
            let path = fixtures::fixtures_dir().join(format!("findings/{name}.json"));
            let json: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
            let expected: BTreeMap<String, Option<Vec<ScriptStep>>> =
                serde_json::from_value(json["scripts"].clone()).unwrap_or_default();
            let repo = fixtures::repo(name);
            for (script, steps) in expected {
                let found = ShellScripts.steps(&repo, Path::new(&script));
                assert_eq!(found, steps, "{name}: {script}");
            }
        }
    }

    fn read(files: &[(&str, &str)]) -> Option<Vec<Row>> {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let steps = ShellScripts.steps(dir.path(), Path::new(files[0].0))?;
        let rows = steps.into_iter();
        Some(
            rows.map(|s| (s.command, s.file.display().to_string(), s.line))
                .collect(),
        )
    }

    fn commands_of(script: &str) -> Option<Vec<String>> {
        read(&[("x.sh", script)]).map(|rows| rows.into_iter().map(|row| row.0).collect())
    }

    fn row(command: &str, file: &str, line: u32) -> Row {
        (command.to_string(), file.to_string(), line)
    }

    #[test]
    fn set_up_output_tests_and_keyword_lines_are_skipped() {
        let script = "#!/bin/sh\n\n# note\nset -eu\necho hi\nprintf x\ncd ..\nunset A\n\
                      export A=1\ntrap x EXIT\nexit 0\nreturn 1\ntrue\n: ok\nA=1\n\
                      [ -d x ] && y\n[[ -f x ]]\ntest -f x\nif ! command -v x; then\n\
                      elif y; then\nelse\nfi\ncargo test # run them\n";
        assert_eq!(commands_of(script), Some(vec!["cargo test".to_string()]));
    }

    #[test]
    fn steps_keep_their_line_numbers() {
        let rows = read(&[("x.sh", "set -e\n\ncargo fmt\n  cargo test  \n")]);
        let expected = vec![row("cargo fmt", "x.sh", 3), row("cargo test", "x.sh", 4)];
        assert_eq!(rows, Some(expected));
    }

    #[test]
    fn a_continued_line_is_one_step_on_its_first_line() {
        let rows = read(&[("x.sh", "cargo clippy \\\n  -- -D warnings\n")]);
        let expected = vec![row("cargo clippy -- -D warnings", "x.sh", 1)];
        assert_eq!(rows, Some(expected));
    }

    #[test]
    fn scripts_that_are_not_a_plain_list_give_none() {
        for script in [
            "usage() {\n  echo x\n}\n",
            "{\n  cargo test\n}\n",
            "(cd x && make)\n",
            "cat <<EOF\nhi\nEOF\n",
            "case $1 in\n  a) b ;;\nesac\n",
            "for x in a b; do\n  echo $x\ndone\n",
            "while true; do\n  sleep 1\ndone\n",
            "until x; do y; done\n",
            "do\n",
            "done\n",
            "awk '\n  { print }\n' file\n",
            "cargo test \\\n",
        ] {
            assert_eq!(commands_of(script), None, "{script}");
        }
    }

    #[test]
    fn quotes_and_variables_do_not_look_like_blocks() {
        let script = "echo \"it's fine ()\"\nroot=$(cd \"$(dirname \"$0\")/..\" && pwd)\n\
                      cargo test \"${ARGS}\"\n";
        assert_eq!(commands_of(script), Some(vec!["cargo test".to_string()]));
    }

    #[test]
    fn a_missing_script_gives_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(ShellScripts.steps(dir.path(), Path::new("nope.sh")), None);
    }

    #[test]
    fn calls_are_replaced_by_the_called_scripts_steps() {
        let rows = read(&[
            (
                "hook",
                "./scripts/a.sh\nexec bash \"$root/scripts/b.sh\" \"$@\"\n\
                 sh \"$(dirname \"$0\")/../scripts/a.sh\"\n",
            ),
            ("scripts/a.sh", "cargo fmt\n"),
            ("scripts/b.sh", "set -e\ncargo test\n"),
        ]);
        let expected = vec![
            row("cargo fmt", "scripts/a.sh", 1),
            row("cargo test", "scripts/b.sh", 2),
            row("cargo fmt", "scripts/a.sh", 1),
        ];
        assert_eq!(rows, Some(expected));
    }

    #[test]
    fn calls_that_cannot_be_read_stay_as_the_call() {
        let rows = read(&[
            (
                "hook",
                "./scripts/missing.sh --flag\nbash scripts/loop.sh\n",
            ),
            ("scripts/loop.sh", "for x in a; do y; done\n"),
        ]);
        let expected = vec![
            row("sh scripts/missing.sh", "hook", 1),
            row("sh scripts/loop.sh", "hook", 2),
        ];
        assert_eq!(rows, Some(expected));
    }

    #[test]
    fn calls_are_followed_three_scripts_deep() {
        let rows = read(&[
            ("a.sh", "sh b.sh\n"),
            ("b.sh", "sh c.sh\n"),
            ("c.sh", "sh d.sh\n"),
            ("d.sh", "cargo test\n"),
        ]);
        assert_eq!(rows, Some(vec![row("sh d.sh", "c.sh", 1)]));
    }

    #[test]
    fn a_script_calling_itself_stops_at_the_depth_limit() {
        let rows = read(&[("a.sh", "cargo fmt\nsh a.sh\n")]);
        let expected = vec![
            row("cargo fmt", "a.sh", 1),
            row("cargo fmt", "a.sh", 1),
            row("cargo fmt", "a.sh", 1),
            row("sh a.sh", "a.sh", 2),
        ];
        assert_eq!(rows, Some(expected));
    }
}
