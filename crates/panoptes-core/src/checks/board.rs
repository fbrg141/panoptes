//! Assembles findings into a repository's check board.
//!
//! Script calls are expanded into their steps, aliases resolved, findings
//! with the same command merged into one [`Check`], and each check named from
//! [`known_tools`](super::known_tools) or, for a local script, from its file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::known_tools;
use super::normalize_command;
use crate::model::{
    AliasResolver, BoardSummary, Category, Check, CheckBoard, CheckFinding, ScriptReader,
    SourceRef, Trigger,
};

/// Builds the board for `repo` from every scanner's findings, following the
/// steps in `docs/swarm-plan.md`. Reads only the header comments of local
/// scripts that are not in the known-tool table.
pub fn build_board(
    repo: &Path,
    findings: Vec<CheckFinding>,
    scripts: &dyn ScriptReader,
    aliases: &dyn AliasResolver,
) -> CheckBoard {
    let mut scanned: BTreeSet<PathBuf> = findings.iter().map(|f| f.source.file.clone()).collect();
    let mut merged: BTreeMap<String, (BTreeSet<Trigger>, Vec<SourceRef>)> = BTreeMap::new();
    for finding in findings
        .into_iter()
        .flat_map(|finding| expand(repo, finding, scripts))
    {
        let command = resolve(repo, &finding.command, aliases);
        let entry = merged.entry(command).or_default();
        entry.0.insert(finding.trigger);
        entry.1.push(finding.source);
    }
    let mut columns: BTreeMap<Category, Vec<Check>> = BTreeMap::new();
    for (command, (triggers, sources)) in merged {
        let check = make_check(repo, command, triggers, sources);
        scanned.extend(check.sources.iter().map(|s| s.file.clone()));
        columns.entry(check.category).or_default().push(check);
    }
    for checks in columns.values_mut() {
        checks.sort_by(|a, b| (&a.sources[0], &a.command).cmp(&(&b.sources[0], &b.command)));
    }
    let columns: Vec<(Category, Vec<Check>)> = columns.into_iter().collect();
    CheckBoard {
        repo: repo.to_path_buf(),
        summary: summarize(&columns),
        columns,
        scanned: scanned.into_iter().collect(),
    }
}

/// A finding whose command calls a local script becomes one finding per step
/// when the reader can read the script; otherwise it stays as it is.
fn expand(repo: &Path, finding: CheckFinding, scripts: &dyn ScriptReader) -> Vec<CheckFinding> {
    let command = normalize_command(&finding.command);
    let steps = script_call(&command).and_then(|script| scripts.steps(repo, Path::new(script)));
    match steps {
        Some(steps) => steps
            .into_iter()
            .map(|step| CheckFinding {
                command: step.command,
                trigger: finding.trigger,
                source: SourceRef {
                    file: step.file,
                    line: Some(step.line),
                    note: None,
                },
                label: None,
            })
            .collect(),
        None => vec![finding],
    }
}

/// The repository-relative script a normalized command calls: `sh x`,
/// `bash x` or `./x`.
fn script_call(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    match words.next()? {
        "sh" | "bash" => words.next(),
        first => first.strip_prefix("./").filter(|s| !s.is_empty()),
    }
}

/// The command an alias stands for, else the command itself, normalized.
fn resolve(repo: &Path, command: &str, aliases: &dyn AliasResolver) -> String {
    let command = normalize_command(command);
    match aliases.resolve(repo, &command) {
        Some(body) => normalize_command(&body),
        None => command,
    }
}

/// One card from a merged command: sources sorted without duplicates,
/// `ByHand` settled, and name, category and what looked up.
fn make_check(
    repo: &Path,
    command: String,
    mut triggers: BTreeSet<Trigger>,
    mut sources: Vec<SourceRef>,
) -> Check {
    sources.sort();
    sources.dedup();
    let automated = [
        Trigger::Commit,
        Trigger::Push,
        Trigger::Ci,
        Trigger::Scheduled,
    ];
    if automated.iter().any(|t| triggers.contains(t)) {
        triggers.remove(&Trigger::ByHand);
    } else {
        triggers.insert(Trigger::ByHand);
    }
    let (name, category, what) = describe(repo, &command);
    Check {
        name,
        command,
        what,
        category,
        triggers,
        sources,
    }
}

/// Name, category and what: from the known-tool table, else from the local
/// script's file, else the first word in `Runtime`.
fn describe(repo: &Path, command: &str) -> (String, Category, String) {
    if let Some(tool) = known_tools::lookup(command) {
        return (tool.name.to_string(), tool.category, tool.what.to_string());
    }
    if let Some(script) = script_call(command) {
        let stem = Path::new(script)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let text = std::fs::read_to_string(repo.join(script)).unwrap_or_default();
        return (
            script_name(&stem),
            script_category(&stem),
            header_sentence(&text),
        );
    }
    let first = known_tools::tool_words(command)
        .first()
        .copied()
        .or_else(|| command.split_whitespace().next())
        .unwrap_or_default()
        .to_string();
    (first, Category::Runtime, String::new())
}

/// A script's card name from its file stem: `check-` dropped, `test-x`
/// read as `x tests`, dashes as spaces.
fn script_name(stem: &str) -> String {
    let stem = stem.strip_prefix("check-").unwrap_or(stem);
    let name = match stem.strip_prefix("test-") {
        Some(rest) => format!("{rest} tests"),
        None => stem.to_string(),
    };
    name.replace('-', " ")
}

/// A script's column from words in its file stem, checked in order.
fn script_category(stem: &str) -> Category {
    let stem = stem.to_lowercase();
    let rules: [(&[&str], Category); 6] = [
        (&["test", "spec"], Category::Tests),
        (&["type"], Category::Types),
        (&["build"], Category::Build),
        (&["secret", "leak", "audit", "vuln"], Category::Security),
        (&["commit", "msg"], Category::History),
        (
            &["lint", "format", "fmt", "style", "escape"],
            Category::Style,
        ),
    ];
    rules
        .iter()
        .find(|(words, _)| words.iter().any(|w| stem.contains(w)))
        .map_or(Category::Runtime, |(_, category)| *category)
}

/// The first sentence of a script's header comment: the `#` lines after the
/// shebang, joined, up to the first ". " or the final ".".
fn header_sentence(text: &str) -> String {
    let header: Vec<&str> = text
        .lines()
        .skip_while(|line| line.starts_with("#!"))
        .map_while(|line| line.strip_prefix('#'))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let joined = header.join(" ");
    match joined.find(". ") {
        Some(end) => joined[..=end].to_string(),
        None => joined,
    }
}

/// Counts every check, those run both on push and in CI, and those run only
/// by hand.
fn summarize(columns: &[(Category, Vec<Check>)]) -> BoardSummary {
    let checks = columns.iter().flat_map(|(_, checks)| checks);
    let count = |keep: &dyn Fn(&Check) -> bool| checks.clone().filter(|c| keep(c)).count() as u32;
    BoardSummary {
        total: count(&|_| true),
        push_and_ci: count(&|c| {
            c.triggers.contains(&Trigger::Push) && c.triggers.contains(&Trigger::Ci)
        }),
        by_hand_only: count(&|c| c.triggers.contains(&Trigger::ByHand)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ScriptStep;
    use panoptes_harness::fixtures;
    use serde_json::Value;

    /// The script reader and alias resolver the fixture findings record.
    struct Fakes(Value);

    impl Fakes {
        fn panoptes() -> Self {
            let path = fixtures::fixtures_dir().join("findings/panoptes.json");
            Fakes(serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap())
        }

        fn findings(&self) -> Vec<CheckFinding> {
            ["hooks", "ci", "agents", "manifests"]
                .iter()
                .flat_map(|key| {
                    serde_json::from_value::<Vec<CheckFinding>>(self.0[key].clone()).unwrap()
                })
                .collect()
        }
    }

    impl ScriptReader for Fakes {
        fn steps(&self, _repo: &Path, script: &Path) -> Option<Vec<ScriptStep>> {
            let steps = self.0["scripts"].get(script.to_str()?)?.clone();
            serde_json::from_value(steps).unwrap()
        }
    }

    impl AliasResolver for Fakes {
        fn resolve(&self, _repo: &Path, command: &str) -> Option<String> {
            self.0["aliases"]
                .as_array()?
                .iter()
                .find(|pair| pair[0] == command)
                .and_then(|pair| pair[1].as_str().map(String::from))
        }
    }

    /// No scripts and the given aliases.
    struct Plain(&'static [(&'static str, &'static str)]);

    impl ScriptReader for Plain {
        fn steps(&self, _repo: &Path, _script: &Path) -> Option<Vec<ScriptStep>> {
            None
        }
    }

    impl AliasResolver for Plain {
        fn resolve(&self, _repo: &Path, command: &str) -> Option<String> {
            let found = self.0.iter().find(|(alias, _)| *alias == command);
            found.map(|(_, body)| body.to_string())
        }
    }

    fn finding(command: &str, trigger: Trigger, file: &str, line: u32) -> CheckFinding {
        CheckFinding {
            command: command.into(),
            trigger,
            source: SourceRef {
                file: file.into(),
                line: Some(line),
                note: None,
            },
            label: None,
        }
    }

    fn board(findings: Vec<CheckFinding>, aliases: &'static [(&str, &str)]) -> CheckBoard {
        let fakes = Plain(aliases);
        build_board(&fixtures::repo("empty"), findings, &fakes, &fakes)
    }

    fn checks(board: &CheckBoard) -> Vec<&Check> {
        board.columns.iter().flat_map(|(_, c)| c).collect()
    }

    #[test]
    fn the_panoptes_fixture_builds_the_expected_board() {
        let repo = fixtures::repo("panoptes");
        let fakes = Fakes::panoptes();
        let board = build_board(&repo, fakes.findings(), &fakes, &fakes);
        let path = fixtures::fixtures_dir().join("boards/panoptes.json");
        let mut expected: CheckBoard =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        expected.repo = repo;
        assert_eq!(board, expected);
    }

    #[test]
    fn same_commands_merge_their_triggers_and_sorted_sources() {
        let board = board(
            vec![
                finding("cargo test", Trigger::Ci, "b.yml", 4),
                finding("cargo  test", Trigger::Push, "a.sh", 9),
                finding("cargo test", Trigger::Ci, "b.yml", 4),
                finding("cargo test", Trigger::AgentsTold, "a.sh", 2),
            ],
            &[],
        );
        let check = checks(&board)[0];
        assert_eq!(board.summary.total, 1);
        let triggers = [Trigger::Push, Trigger::Ci, Trigger::AgentsTold];
        assert_eq!(check.triggers, triggers.into_iter().collect());
        let at: Vec<(&str, Option<u32>)> = check
            .sources
            .iter()
            .map(|s| (s.file.to_str().unwrap(), s.line))
            .collect();
        assert_eq!(
            at,
            [("a.sh", Some(2)), ("a.sh", Some(9)), ("b.yml", Some(4))]
        );
    }

    #[test]
    fn by_hand_is_dropped_when_automated_and_added_when_not() {
        let board = board(
            vec![
                finding("cargo test", Trigger::ByHand, "Makefile", 1),
                finding("cargo test", Trigger::Scheduled, "a.yml", 1),
                finding("pytest", Trigger::AgentsTold, "AGENTS.md", 3),
            ],
            &[],
        );
        let all = checks(&board);
        assert_eq!(all[0].command, "pytest");
        assert!(all[0].triggers.contains(&Trigger::ByHand));
        assert!(!all[1].triggers.contains(&Trigger::ByHand));
        assert_eq!(board.summary.by_hand_only, 1);
    }

    #[test]
    fn an_alias_merges_with_the_command_it_runs() {
        let board = board(
            vec![
                finding("npm test", Trigger::ByHand, "package.json", 5),
                finding("vitest run", Trigger::Ci, "ci.yml", 8),
            ],
            &[("npm test", "vitest  run")],
        );
        let all = checks(&board);
        assert_eq!(all.len(), 1);
        assert_eq!(
            (all[0].command.as_str(), all[0].name.as_str()),
            ("vitest run", "vitest")
        );
        assert_eq!(all[0].sources.len(), 2);
        assert_eq!(all[0].triggers, [Trigger::Ci].into_iter().collect());
    }

    #[test]
    fn an_unknown_command_is_named_by_its_first_word_in_runtime() {
        let repo = fixtures::repo("empty");
        assert_eq!(
            describe(&repo, "terraform validate"),
            ("terraform".into(), Category::Runtime, String::new())
        );
        assert_eq!(describe(&repo, "npx --yes knip").0, "knip");
        let board = board(
            vec![finding("terraform validate", Trigger::Ci, "a", 1)],
            &[],
        );
        assert_eq!(board.columns[0].0, Category::Runtime);
    }

    #[test]
    fn a_script_is_named_and_filed_from_its_stem() {
        assert_eq!(script_name("check-commit-msg"), "commit msg");
        assert_eq!(script_name("test-check-escapes"), "check escapes tests");
        assert_eq!(script_name("smoke"), "smoke");
        let cases = [
            ("test-types", Category::Tests),
            ("api-spec", Category::Tests),
            ("typecheck", Category::Types),
            ("build-docs", Category::Build),
            ("scan-secrets", Category::Security),
            ("vuln", Category::Security),
            ("check-commit-msg", Category::History),
            ("check-escapes", Category::Style),
            ("fmt", Category::Style),
            ("smoke", Category::Runtime),
        ];
        for (stem, category) in cases {
            assert_eq!(script_category(stem), category, "{stem}");
        }
    }

    #[test]
    fn a_script_what_is_its_header_comments_first_sentence() {
        let text = "#!/bin/sh\n# Validate one commit\n# message. More here.\nset -eu\n# Not this.";
        assert_eq!(header_sentence(text), "Validate one commit message.");
        assert_eq!(header_sentence("#!/bin/sh\n# Only one.\n"), "Only one.");
        assert_eq!(header_sentence("#!/bin/sh\necho hi\n"), "");
        let repo = fixtures::repo("panoptes");
        let (name, category, what) = describe(&repo, "sh scripts/check-escapes.sh");
        assert_eq!((name.as_str(), category), ("escapes", Category::Style));
        assert_eq!(what, "Escape-route check.");
        assert_eq!(describe(&repo, "sh scripts/missing.sh").2, "");
    }

    #[test]
    fn empty_columns_are_left_out_and_the_rest_keep_category_order() {
        let board = board(
            vec![
                finding("smoke-run", Trigger::Ci, "a", 1),
                finding("cargo audit", Trigger::Ci, "b", 1),
                finding("eslint .", Trigger::Push, "c", 1),
            ],
            &[],
        );
        let order: Vec<Category> = board.columns.iter().map(|(c, _)| *c).collect();
        assert_eq!(
            order,
            [Category::Style, Category::Security, Category::Runtime]
        );
        assert!(board.columns.iter().all(|(_, checks)| !checks.is_empty()));
        assert!(self::board(vec![], &[]).columns.is_empty());
    }

    #[test]
    fn summary_and_scanned_cover_every_finding_and_check() {
        let mut hook = finding(
            "sh .githooks/pre-push",
            Trigger::Push,
            ".githooks/pre-push",
            1,
        );
        hook.source.line = None;
        struct Reader;
        impl ScriptReader for Reader {
            fn steps(&self, _repo: &Path, _script: &Path) -> Option<Vec<ScriptStep>> {
                Some(vec![ScriptStep {
                    command: "cargo test".into(),
                    file: "scripts/check.sh".into(),
                    line: 3,
                }])
            }
        }
        let findings = vec![
            hook,
            finding("cargo test", Trigger::Ci, "ci.yml", 7),
            finding("pytest", Trigger::AgentsTold, "AGENTS.md", 2),
        ];
        let board = build_board(Path::new("/r"), findings, &Reader, &Plain(&[]));
        let summary = BoardSummary {
            total: 2,
            push_and_ci: 1,
            by_hand_only: 1,
        };
        assert_eq!(board.summary, summary);
        let scanned: Vec<&str> = board.scanned.iter().map(|p| p.to_str().unwrap()).collect();
        assert_eq!(
            scanned,
            [
                ".githooks/pre-push",
                "AGENTS.md",
                "ci.yml",
                "scripts/check.sh"
            ]
        );
        let rust = checks(&board)[1];
        assert_eq!(rust.command, "cargo test");
        assert_eq!(rust.sources[1].line, Some(3));
    }
}
