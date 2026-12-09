//! Resolves package-manager aliases and finds checks only run by hand.
//!
//! Both read only the repository root's `package.json` and `Makefile`.
//! Cargo, Go and pyproject conventions are never guessed at: a check counts
//! only when the repository names it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::checks::normalize_command;
use crate::model::{AliasResolver, CheckFinding, CheckScanner, SourceRef, Trigger};

/// The script and target names that are checks when nothing else runs them.
const CHECK_NAMES: [&str; 3] = ["test", "lint", "typecheck"];

/// Root lockfiles in the order that settles a repository holding several,
/// the same order discovery uses, with the manager each one names.
const LOCKFILES: [(&str, &str); 5] = [
    ("pnpm-lock.yaml", "pnpm"),
    ("yarn.lock", "yarn"),
    ("package-lock.json", "npm"),
    ("bun.lockb", "bun"),
    ("bun.lock", "bun"),
];

/// Resolves `npm run x`, `pnpm x`, `yarn x`, `bun run x`, `make x` and the
/// like into the command the root `package.json` script or `Makefile`
/// target runs.
pub struct PackageAliases;

impl AliasResolver for PackageAliases {
    fn resolve(&self, repo: &Path, command: &str) -> Option<String> {
        let normalized = normalize_command(command);
        let words: Vec<&str> = normalized.split_whitespace().collect();
        match words.as_slice() {
            ["make", target] => make_recipe(repo, target),
            ["npm" | "pnpm" | "yarn" | "bun", "run", name] => script_body(repo, name),
            [manager, name] => {
                let runs = match *manager {
                    "npm" => matches!(*name, "test" | "start"),
                    "pnpm" | "yarn" => true,
                    _ => false,
                };
                runs.then(|| script_body(repo, name)).flatten()
            }
            _ => None,
        }
    }
}

/// Finds the root `package.json` scripts and `Makefile` targets named
/// `test`, `lint` or `typecheck`, each as one `ByHand` finding run the way
/// its package manager runs it.
pub struct ManualChecks;

impl CheckScanner for ManualChecks {
    fn scan(&self, repo: &Path) -> Vec<CheckFinding> {
        let mut findings = package_findings(repo);
        findings.extend(make_findings(repo));
        findings
    }
}

/// One `ByHand` finding for `command` on `line` of `file`.
fn by_hand(command: String, file: &str, line: u32) -> CheckFinding {
    CheckFinding {
        command,
        trigger: Trigger::ByHand,
        source: SourceRef {
            file: PathBuf::from(file),
            line: Some(line),
            note: None,
        },
        label: None,
    }
}

/// The check scripts of the root `package.json`, in the order they appear.
fn package_findings(repo: &Path) -> Vec<CheckFinding> {
    let Ok(text) = fs::read_to_string(repo.join("package.json")) else {
        return Vec::new();
    };
    let Ok(manifest) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let manager = package_manager(repo, &manifest);
    let mut findings: Vec<CheckFinding> = CHECK_NAMES
        .iter()
        .filter(|name| script_in(&manifest, name).is_some())
        .filter_map(|name| {
            let line = script_line(&text, name)?;
            Some(by_hand(
                format!("{manager} run {name}"),
                "package.json",
                line,
            ))
        })
        .collect();
    findings.sort_by_key(|finding| finding.source.line);
    findings
}

/// The check targets of the root `Makefile`, in the order they appear.
fn make_findings(repo: &Path) -> Vec<CheckFinding> {
    let Ok(text) = fs::read_to_string(repo.join("Makefile")) else {
        return Vec::new();
    };
    make_rules(&text)
        .into_iter()
        .filter(|rule| CHECK_NAMES.contains(&rule.target.as_str()))
        .map(|rule| by_hand(format!("make {}", rule.target), "Makefile", rule.line))
        .collect()
}

/// The manager that runs the root package's scripts: the first root
/// lockfile, else the `packageManager` field, else npm.
fn package_manager(repo: &Path, manifest: &Value) -> &'static str {
    if let Some((_, manager)) = LOCKFILES
        .iter()
        .find(|(lockfile, _)| repo.join(lockfile).is_file())
    {
        return manager;
    }
    let declared = manifest
        .get("packageManager")
        .and_then(Value::as_str)
        .map(|field| field.split('@').next().unwrap_or(field));
    match declared {
        Some("pnpm") => "pnpm",
        Some("yarn") => "yarn",
        Some("bun") => "bun",
        _ => "npm",
    }
}

/// The non-empty body of script `name` in a parsed `package.json`.
fn script_in(manifest: &Value, name: &str) -> Option<String> {
    let body = manifest.get("scripts")?.get(name)?.as_str()?.trim();
    (!body.is_empty()).then(|| body.to_string())
}

/// The body of script `name` in the root `package.json`.
fn script_body(repo: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(repo.join("package.json")).ok()?;
    let manifest = serde_json::from_str::<Value>(&text).ok()?;
    script_in(&manifest, name)
}

/// The 1-based line that defines script `name`: the first line from the
/// `"scripts"` key on that holds the key `"name"`.
fn script_line(text: &str, name: &str) -> Option<u32> {
    let start = text.find("\"scripts\"")?;
    let key = format!("\"{name}\"");
    let mut offset = start;
    while let Some(found) = text[offset..].find(&key) {
        let at = offset + found;
        let rest = &text[at + key.len()..];
        if rest.trim_start().starts_with(':') {
            return Some(text[..at].matches('\n').count() as u32 + 1);
        }
        offset = at + key.len();
    }
    None
}

/// One `Makefile` rule: its target, the 1-based line naming it and its
/// recipe lines with the `@`, `-` and `+` prefixes stripped.
struct MakeRule {
    target: String,
    line: u32,
    recipe: Vec<String>,
}

/// The recipe of target `target` in the root `Makefile`, its lines joined
/// with ` && `.
fn make_recipe(repo: &Path, target: &str) -> Option<String> {
    let text = fs::read_to_string(repo.join("Makefile")).ok()?;
    let rule = make_rules(&text)
        .into_iter()
        .find(|rule| rule.target == target)?;
    (!rule.recipe.is_empty()).then(|| rule.recipe.join(" && "))
}

/// The plain named rules of a `Makefile`, in order. Variable assignments,
/// comments, special targets (`.PHONY`) and pattern rules are skipped.
fn make_rules(text: &str) -> Vec<MakeRule> {
    let mut rules: Vec<MakeRule> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(recipe) = line.strip_prefix('\t') {
            let command = recipe.trim_start_matches(['@', '-', '+']).trim();
            if !command.is_empty() && !command.starts_with('#') {
                for &rule in &open {
                    rules[rule].recipe.push(command.to_string());
                }
            }
            continue;
        }
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        open.clear();
        for target in rule_targets(line) {
            open.push(rules.len());
            rules.push(MakeRule {
                target,
                line: index as u32 + 1,
                recipe: Vec::new(),
            });
        }
    }
    rules
}

/// The plain targets a rule line names, or none for any other line.
fn rule_targets(line: &str) -> Vec<String> {
    let Some(colon) = line.find(':') else {
        return Vec::new();
    };
    let (names, rest) = line.split_at(colon);
    if rest.starts_with(":=") || rest.starts_with("::=") || names.contains('=') {
        return Vec::new();
    }
    names
        .split_whitespace()
        .filter(|name| {
            !name.starts_with('.')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        })
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_fixtures as fixtures;

    const REPOS: [&str; 4] = ["panoptes", "node-husky", "python-precommit", "empty"];

    const SCRIPTS: &str = "{\n  \"scripts\": {\n    \"lint\": \"eslint .\",\n    \"test\": \"vitest run\",\n    \"dev\": \"vite\"\n  }\n}\n";

    fn expected(name: &str) -> Value {
        let path = fixtures::fixtures_dir()
            .join("findings")
            .join(format!("{name}.json"));
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    fn repo_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            fs::write(dir.path().join(name), text).unwrap();
        }
        dir
    }

    fn commands(repo: &Path) -> Vec<(String, u32)> {
        ManualChecks
            .scan(repo)
            .into_iter()
            .map(|finding| (finding.command, finding.source.line.unwrap()))
            .collect()
    }

    fn found(command: &str, line: u32) -> (String, u32) {
        (command.to_string(), line)
    }

    #[test]
    fn every_fixture_repo_gives_its_expected_manual_checks() {
        for name in REPOS {
            let manifests: Vec<CheckFinding> =
                serde_json::from_value(expected(name)["manifests"].clone()).unwrap();
            assert_eq!(
                ManualChecks.scan(&fixtures::repo(name)),
                manifests,
                "{name}"
            );
        }
    }

    #[test]
    fn every_fixture_alias_resolves_as_expected() {
        for name in REPOS {
            let aliases: Vec<(String, Option<String>)> =
                serde_json::from_value(expected(name)["aliases"].clone()).unwrap();
            for (command, resolved) in aliases {
                assert_eq!(
                    PackageAliases.resolve(&fixtures::repo(name), &command),
                    resolved,
                    "{name}: {command}"
                );
            }
        }
    }

    #[test]
    fn a_pnpm_lockfile_runs_scripts_with_pnpm() {
        let dir = repo_with(&[("package.json", SCRIPTS), ("pnpm-lock.yaml", "")]);
        assert_eq!(
            commands(dir.path()),
            vec![found("pnpm run lint", 3), found("pnpm run test", 4)]
        );
        for alias in ["pnpm lint", "pnpm run lint"] {
            assert_eq!(
                PackageAliases.resolve(dir.path(), alias).as_deref(),
                Some("eslint .")
            );
        }
    }

    #[test]
    fn a_yarn_lockfile_runs_scripts_with_yarn() {
        let dir = repo_with(&[("package.json", SCRIPTS), ("yarn.lock", "")]);
        assert_eq!(
            commands(dir.path()),
            vec![found("yarn run lint", 3), found("yarn run test", 4)]
        );
        for alias in ["yarn test", "yarn run test", "bun run test", "npm test"] {
            assert_eq!(
                PackageAliases.resolve(dir.path(), alias).as_deref(),
                Some("vitest run"),
                "{alias}"
            );
        }
    }

    #[test]
    fn a_declared_package_manager_applies_without_a_lockfile() {
        let manifest = "{\"packageManager\": \"pnpm@9.1.0\", \"scripts\": {\"test\": \"jest\"}}";
        let dir = repo_with(&[("package.json", manifest)]);
        assert_eq!(commands(dir.path()), vec![found("pnpm run test", 1)]);
    }

    #[test]
    fn a_makefile_target_joins_its_recipe_lines() {
        let makefile = "VAR := 1\n.PHONY: lint test\n\nlint: deps\n\t@ruff check .\n\t-mypy src\n\n# note\ntest:\n\tpytest\nbuild:\n\tcargo build\n";
        let dir = repo_with(&[("Makefile", makefile)]);
        assert_eq!(
            PackageAliases.resolve(dir.path(), "make lint").as_deref(),
            Some("ruff check . && mypy src")
        );
        assert_eq!(
            PackageAliases.resolve(dir.path(), "make test").as_deref(),
            Some("pytest")
        );
        assert_eq!(
            commands(dir.path()),
            vec![found("make lint", 4), found("make test", 9)]
        );
    }

    #[test]
    fn a_missing_script_or_target_resolves_to_nothing() {
        let dir = repo_with(&[("package.json", SCRIPTS), ("Makefile", "all:\n\techo\n")]);
        for alias in [
            "npm run typecheck",
            "npm lint",
            "npm dev",
            "pnpm format",
            "bun dev",
            "make lint",
            "cargo test",
            "npm run",
        ] {
            assert_eq!(PackageAliases.resolve(dir.path(), alias), None, "{alias}");
        }
        assert_eq!(
            PackageAliases.resolve(dir.path(), "npm run dev").as_deref(),
            Some("vite")
        );
    }

    #[test]
    fn cargo_go_and_pyproject_are_never_manual_checks() {
        let dir = repo_with(&[
            ("Cargo.toml", "[package]\nname = \"x\"\n"),
            ("go.mod", "module x\n"),
            ("pyproject.toml", "[tool.pytest.ini_options]\n"),
        ]);
        assert!(ManualChecks.scan(dir.path()).is_empty());
    }
}
