//! Finds the git hooks a repository installs: the hook directory git runs
//! (`core.hooksPath`, `.githooks/`, `.husky/` or `.git/hooks/`), and the
//! commands `lefthook.yml` and `.pre-commit-config.yaml` configure.
//!
//! Everything is read as text; no git process runs and no YAML library is
//! used, only the small subset of each file these hooks need.

use std::fs;
use std::path::{Path, PathBuf};

use crate::checks::normalize_command;
use crate::model::{CheckFinding, CheckScanner, SourceRef, Trigger};

/// The hook scanner. See the "Hooks (task 8)" rules in docs/swarm-plan.md.
pub struct GitHooks;

impl CheckScanner for GitHooks {
    fn scan(&self, repo: &Path) -> Vec<CheckFinding> {
        let mut findings = hook_dir_findings(repo);
        findings.extend(lefthook_findings(repo));
        findings.extend(pre_commit_findings(repo));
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

/// The trigger of a hook git runs under `name`, for the hooks Panoptes shows.
fn hook_trigger(name: &str) -> Option<Trigger> {
    match name {
        "pre-commit" | "commit-msg" => Some(Trigger::Commit),
        "pre-push" => Some(Trigger::Push),
        _ => None,
    }
}

fn finding(command: &str, trigger: Trigger, file: PathBuf, line: Option<u32>) -> CheckFinding {
    CheckFinding {
        command: normalize_command(command),
        trigger,
        source: SourceRef {
            file,
            line,
            note: None,
        },
        label: None,
    }
}

/// One finding per hook script in the directory git runs hooks from.
fn hook_dir_findings(repo: &Path) -> Vec<CheckFinding> {
    let Some(dir) = hook_dir(repo) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| {
            let trigger = hook_trigger(entry.file_name().to_str()?)?;
            let path = entry.path();
            let file = path.strip_prefix(repo).unwrap_or(&path).to_path_buf();
            let command = format!("sh {}", file.display());
            Some(finding(&command, trigger, file, None))
        })
        .collect()
}

/// The hook directory: `core.hooksPath` when set, else the first of
/// `.githooks/`, `.husky/` and the git directory's `hooks/` that exists.
fn hook_dir(repo: &Path) -> Option<PathBuf> {
    let git_dir = common_git_dir(repo);
    if let Some(path) = git_dir
        .as_ref()
        .and_then(|dir| fs::read_to_string(dir.join("config")).ok())
        .and_then(|config| hooks_path(&config))
    {
        return Some(repo.join(path));
    }
    [repo.join(".githooks"), repo.join(".husky")]
        .into_iter()
        .chain(git_dir.map(|dir| dir.join("hooks")))
        .find(|dir| dir.is_dir())
}

/// The directory holding the repository's config and hooks. For a worktree,
/// whose `.git` is a file, it follows `gitdir:` and then `commondir`.
fn common_git_dir(repo: &Path) -> Option<PathBuf> {
    let dot_git = repo.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = fs::read_to_string(&dot_git).ok()?;
    let git_dir = repo.join(text.trim().strip_prefix("gitdir:")?.trim());
    match fs::read_to_string(git_dir.join("commondir")) {
        Ok(common) => Some(git_dir.join(common.trim())),
        Err(_) => Some(git_dir),
    }
}

/// The last `hooksPath` in the `[core]` section of a git config file.
fn hooks_path(config: &str) -> Option<String> {
    let mut in_core = false;
    let mut found = None;
    for line in config.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            in_core = section
                .trim_end_matches(']')
                .trim()
                .eq_ignore_ascii_case("core");
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if in_core && key.trim().eq_ignore_ascii_case("hookspath") {
            found = Some(config_value(value)).filter(|value| !value.is_empty());
        }
    }
    found
}

/// A git config value without its quotes or trailing comment.
fn config_value(value: &str) -> String {
    let value = value.trim();
    if let Some(quoted) = value.strip_prefix('"') {
        return quoted.split('"').next().unwrap_or("").to_string();
    }
    let end = value.find(['#', ';']).unwrap_or(value.len());
    value[..end].trim().to_string()
}

/// One non-blank, non-comment line of a YAML file.
struct YamlLine<'a> {
    number: u32,
    /// The column the line starts at, the `-` of a list item included.
    start: usize,
    /// Whether the line starts a list item.
    item: bool,
    key: Option<&'a str>,
    value: &'a str,
    /// The line without its indentation.
    text: &'a str,
}

fn yaml_lines(text: &str) -> Vec<YamlLine<'_>> {
    text.lines()
        .zip(1..)
        .filter_map(|(raw, number)| {
            let trimmed = raw.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let content = trimmed.find(" #").map_or(trimmed, |end| &trimmed[..end]);
            let (item, content) = match content.strip_prefix('-') {
                Some(rest) if rest.is_empty() || rest.starts_with(' ') => (true, rest.trim()),
                _ => (false, content.trim_end()),
            };
            let (key, value) = match content.split_once(':') {
                Some((key, value)) if value.is_empty() || value.starts_with(' ') => {
                    (Some(key.trim()), unquote(value.trim()))
                }
                _ => (None, unquote(content)),
            };
            Some(YamlLine {
                number,
                start: raw.len() - trimmed.len(),
                item,
                key,
                value,
                text: trimmed.trim_end(),
            })
        })
        .collect()
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

/// The first of `names` that exists in `repo`, with its text.
fn read_first(repo: &Path, names: &[&str]) -> Option<(PathBuf, String)> {
    names.iter().find_map(|name| {
        let text = fs::read_to_string(repo.join(name)).ok()?;
        Some((PathBuf::from(name), text))
    })
}

/// One finding per `run:` under a lefthook `pre-commit`, `commit-msg` or
/// `pre-push` hook, on the line that names the command.
fn lefthook_findings(repo: &Path) -> Vec<CheckFinding> {
    let names = [
        "lefthook.yml",
        "lefthook.yaml",
        ".lefthook.yml",
        ".lefthook.yaml",
    ];
    let Some((file, text)) = read_first(repo, &names) else {
        return Vec::new();
    };
    let lines = yaml_lines(&text);
    let mut findings = Vec::new();
    let mut trigger = None;
    let mut parents: Vec<(usize, u32)> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = &lines[index];
        index += 1;
        if line.start == 0 {
            trigger = line.key.and_then(hook_trigger);
            parents.clear();
            continue;
        }
        while parents
            .last()
            .is_some_and(|(start, _)| *start >= line.start)
        {
            parents.pop();
        }
        let declared = match parents.last() {
            Some((_, number)) if !line.item => *number,
            _ => line.number,
        };
        parents.push((line.start, line.number));
        let (Some(trigger), Some("run")) = (trigger, line.key) else {
            continue;
        };
        let mut command = line.value.to_string();
        if command.starts_with(['|', '>']) {
            let body: Vec<&str> = lines[index..]
                .iter()
                .take_while(|next| next.start > line.start)
                .map(|next| next.text)
                .collect();
            index += body.len();
            command = body.join(" && ");
        }
        findings.push(finding(&command, trigger, file.clone(), Some(declared)));
    }
    findings
}

/// A pre-commit hook as read so far.
#[derive(Default)]
struct PreCommitHook {
    line: u32,
    local: bool,
    id: Option<String>,
    name: Option<String>,
    entry: Option<String>,
    stages: Option<Vec<String>>,
}

/// Which list the following `- value` lines belong to.
enum Collecting {
    Nothing,
    Stages,
    DefaultStages,
}

/// One finding per hook in `.pre-commit-config.yaml`: a local hook's
/// `entry:`, else its `id`, with `name:` as the label.
fn pre_commit_findings(repo: &Path) -> Vec<CheckFinding> {
    let Some((file, text)) = read_first(repo, &[".pre-commit-config.yaml"]) else {
        return Vec::new();
    };
    let mut hooks = Vec::new();
    let mut default_stages: Option<Vec<String>> = None;
    let mut local = false;
    let mut hook: Option<PreCommitHook> = None;
    let mut collecting = Collecting::Nothing;
    for line in yaml_lines(&text) {
        match (line.item, line.key, &collecting) {
            (true, None, Collecting::Stages) => {
                if let Some(hook) = hook.as_mut() {
                    hook.stages.get_or_insert_default().push(line.value.into());
                }
                continue;
            }
            (true, None, Collecting::DefaultStages) => {
                default_stages
                    .get_or_insert_default()
                    .push(line.value.into());
                continue;
            }
            _ => collecting = Collecting::Nothing,
        }
        let Some(key) = line.key else { continue };
        if key == "repo" {
            hooks.extend(hook.take());
            local = line.value == "local";
        } else if line.item {
            hooks.extend(hook.take());
            hook = Some(PreCommitHook {
                line: line.number,
                local,
                ..PreCommitHook::default()
            });
        }
        let value = Some(line.value.to_string()).filter(|value| !value.is_empty());
        match (key, hook.as_mut()) {
            ("default_stages", _) if line.start == 0 => {
                default_stages = value.as_deref().map(inline_list);
                collecting = Collecting::DefaultStages;
            }
            ("id", Some(hook)) => hook.id = value,
            ("name", Some(hook)) => hook.name = value,
            ("entry", Some(hook)) => hook.entry = value,
            ("stages", Some(hook)) => {
                hook.stages = value.as_deref().map(inline_list);
                collecting = Collecting::Stages;
            }
            _ => {}
        }
    }
    hooks.extend(hook);
    hooks
        .into_iter()
        .filter_map(|hook| pre_commit_finding(hook, default_stages.as_deref(), &file))
        .collect()
}

fn pre_commit_finding(
    hook: PreCommitHook,
    default_stages: Option<&[String]>,
    file: &Path,
) -> Option<CheckFinding> {
    let stages = hook.stages.as_deref().or(default_stages);
    let trigger = stages.map_or(Some(Trigger::Commit), stages_trigger)?;
    let command = match (&hook.entry, hook.local) {
        (Some(entry), true) => entry,
        _ => hook.id.as_ref()?,
    };
    let mut found = finding(command, trigger, file.to_path_buf(), Some(hook.line));
    found.label = hook.name;
    Some(found)
}

/// The items of an inline YAML list such as `[pre-push, manual]`.
fn inline_list(value: &str) -> Vec<String> {
    value
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|item| unquote(item.trim()).to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// The trigger for a hook's stages: `Push` when it runs before a push, else
/// `Commit` when it runs on a commit, else none.
fn stages_trigger(stages: &[String]) -> Option<Trigger> {
    let has = |names: &[&str]| stages.iter().any(|stage| names.contains(&stage.as_str()));
    if has(&["pre-push", "push"]) {
        Some(Trigger::Push)
    } else if has(&["pre-commit", "commit", "commit-msg"]) {
        Some(Trigger::Commit)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_harness::fixtures;

    type Row = (String, Trigger, String, Option<u32>, Option<String>);

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn rows(repo: &Path) -> Vec<Row> {
        GitHooks
            .scan(repo)
            .into_iter()
            .map(|f| {
                let file = f.source.file.display().to_string();
                (f.command, f.trigger, file, f.source.line, f.label)
            })
            .collect()
    }

    fn script(path: &str, trigger: Trigger) -> Row {
        (format!("sh {path}"), trigger, path.into(), None, None)
    }

    fn config(file: &str, command: &str, trigger: Trigger, line: u32) -> Row {
        (command.into(), trigger, file.into(), Some(line), None)
    }

    #[test]
    fn every_fixture_repo_gives_its_expected_hooks() {
        for name in ["panoptes", "node-husky", "python-precommit", "empty"] {
            let path = fixtures::fixtures_dir().join(format!("findings/{name}.json"));
            let value: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
            let expected: Vec<CheckFinding> =
                serde_json::from_value(value["hooks"].clone()).unwrap();
            assert_eq!(GitHooks.scan(&fixtures::repo(name)), expected, "{name}");
        }
    }

    #[test]
    fn hooks_path_in_git_config_wins_over_the_other_directories() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let text = "[core]\n\tbare = false\n\thooksPath = \"tools/hooks\" # by setup\n";
        write(repo, ".git/config", text);
        write(repo, "tools/hooks/pre-push", "cargo test\n");
        write(repo, ".githooks/pre-commit", "cargo fmt\n");
        write(repo, ".git/hooks/pre-commit", "cargo fmt\n");
        assert_eq!(
            rows(repo),
            vec![script("tools/hooks/pre-push", Trigger::Push)]
        );
    }

    #[test]
    fn a_worktree_reads_hooks_path_from_the_common_git_dir() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("wt");
        let git_dir = dir.path().join("main/.git/worktrees/wt");
        write(
            dir.path(),
            "main/.git/config",
            "[core]\nhookspath = .githooks\n",
        );
        write(&git_dir, "commondir", "../..\n");
        write(&repo, ".git", &format!("gitdir: {}\n", git_dir.display()));
        write(&repo, ".githooks/commit-msg", "check\n");
        assert_eq!(
            rows(&repo),
            vec![script(".githooks/commit-msg", Trigger::Commit)]
        );
    }

    #[test]
    fn git_hooks_are_read_without_samples_or_other_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        write(repo, ".git/config", "[core]\n\tbare = false\n");
        for name in [
            "pre-commit.sample",
            "pre-push.sample",
            "post-checkout",
            "pre-rebase",
            "pre-commit",
        ] {
            write(repo, &format!(".git/hooks/{name}"), "true\n");
        }
        assert_eq!(
            rows(repo),
            vec![script(".git/hooks/pre-commit", Trigger::Commit)]
        );
    }

    #[test]
    fn lefthook_gives_each_command_on_the_line_that_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let text = "\
pre-commit:
  parallel: true
  commands:
    lint:
      glob: \"*.js\"
      run: npx eslint {staged_files}
    types:
      run: npx tsc --noEmit
pre-push:
  jobs:
    - name: test
      run: |
        npm test
        npm run e2e
post-checkout:
  commands:
    deps:
      run: npm install
";
        write(repo, "lefthook.yml", text);
        let file = "lefthook.yml";
        assert_eq!(
            rows(repo),
            vec![
                config(file, "npx eslint {staged_files}", Trigger::Commit, 4),
                config(file, "npx tsc --noEmit", Trigger::Commit, 7),
                config(file, "npm test && npm run e2e", Trigger::Push, 11),
            ]
        );
    }

    #[test]
    fn pre_commit_stages_choose_the_trigger() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let text = "\
repos:
  - repo: local
    hooks:
      - id: a
        entry: run-a
        stages: [pre-push]
      - id: b
        name: B
        entry: run-b --x
        stages: [push]
      - id: c
        entry: run-c
        stages:
          - commit-msg
      - id: d
        entry: run-d
        stages: [post-checkout, manual]
  - repo: https://example.com/hooks
    hooks:
      - id: e
        entry: ignored
";
        write(repo, ".pre-commit-config.yaml", text);
        let file = ".pre-commit-config.yaml";
        let mut labelled = config(file, "run-b --x", Trigger::Push, 7);
        labelled.4 = Some("B".into());
        assert_eq!(
            rows(repo),
            vec![
                config(file, "run-a", Trigger::Push, 4),
                labelled,
                config(file, "run-c", Trigger::Commit, 11),
                config(file, "e", Trigger::Commit, 20),
            ]
        );
    }

    #[test]
    fn default_stages_apply_to_hooks_without_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let text = "\
default_stages: [pre-push]
repos:
  - repo: x
    hooks:
      - id: mypy
      - id: black
        stages: [pre-commit]
";
        write(repo, ".pre-commit-config.yaml", text);
        let file = ".pre-commit-config.yaml";
        assert_eq!(
            rows(repo),
            vec![
                config(file, "mypy", Trigger::Push, 5),
                config(file, "black", Trigger::Commit, 6),
            ]
        );
    }
}
