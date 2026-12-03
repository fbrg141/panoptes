//! Command discovery: the commands a repository already defines, found with
//! no setup from the user.
//!
//! Discovery reads a repository tree, never a checked-out directory and never
//! a process, so the answer is deterministic and testable. For a claim it
//! answers with the first source that defines the claim's kind, in this
//! order:
//!
//! 1. `package.json` scripts (`test`, `build`, `lint`, `typecheck`), run with
//!    the package manager the lockfile names;
//! 2. `Cargo.toml` (`cargo test`, `cargo build`, `cargo clippy`);
//! 3. `Makefile` targets (`test`, `build`, `lint`);
//! 4. `pyproject.toml` (`pytest`, when the file configures it);
//! 5. `go.mod` (`go test ./...`, `go build ./...`).
//!
//! Package scripts are the only source that knows scopes: a JavaScript
//! workspace can hold several packages, so a scoped claim ("the api tests
//! pass") names the package whose directory or `name` matches. The other
//! sources describe the whole repository and answer any scope, which is what
//! makes a claim about one repository of a workspace check the right code.
//!
//! A repository that defines no command for a claim is *unchecked*:
//! [`discover`] returns `None` and the claim shows nothing, the same way a
//! claim that held shows nothing.
//!
//! # The optional override
//!
//! A repository may state its own commands in `.panoptes/checks.toml` at its
//! root. The file replaces discovery for the kinds it names and is never
//! required:
//!
//! ```toml
//! [tests]
//! command = "pnpm run test:ci"
//! directory = "packages/api"
//!
//! [lint]
//! command = "make lint"
//! ```
//!
//! A section is one kind's name. `command` is the command line and
//! `directory` is where to run it, relative to the repository root and
//! defaulting to the root. A missing, empty, unreadable or malformed file
//! changes nothing: discovery falls back to the manifests, and a malformed
//! entry never runs a command somewhere the user did not mean.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::checks::CheckKind;

/// Where a repository may state its own commands, relative to its root.
pub const OVERRIDE_PATH: &str = ".panoptes/checks.toml";

/// The files of one repository tree, by `/`-separated path relative to its
/// root. [`BTreeMap`] implements it, which is what the tests and any caller
/// holding the tree's contents use; the runner implements it over the
/// materialised tree it checks.
pub trait FileTree {
    /// The contents of the file at `path`, if the tree has it.
    fn read(&self, path: &str) -> Option<String>;

    /// Every path whose file name is exactly `name`, sorted. Discovery
    /// ignores dependency directories itself, so an implementation does not
    /// have to know which directories those are.
    fn paths_named(&self, name: &str) -> Vec<String>;
}

impl FileTree for BTreeMap<String, String> {
    fn read(&self, path: &str) -> Option<String> {
        self.get(path).cloned()
    }

    fn paths_named(&self, name: &str) -> Vec<String> {
        self.keys()
            .filter(|path| file_name(path) == name)
            .cloned()
            .collect()
    }
}

/// What a claim asks for: the kind of check that can confirm it, and the
/// package a scoped claim names (`"api"` for "the api tests pass").
///
/// A scope is normalized on the way in, because claims quote paths in the
/// shapes people write them: `./packages/api/` names the same package as
/// `packages/api`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRequest {
    kind: CheckKind,
    scope: Option<String>,
}

impl CheckRequest {
    /// A request for `kind`, narrowed to `scope` when the claim names one.
    pub fn new(kind: CheckKind, scope: Option<&str>) -> Self {
        Self {
            kind,
            scope: scope.and_then(normalized_scope),
        }
    }

    /// The kind of check the claim asks for.
    pub fn kind(&self) -> CheckKind {
        self.kind
    }

    /// The package the claim names, normalized, if it names one.
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }
}

/// The manifest family a discovered command was read from, in discovery
/// precedence order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CheckSource {
    /// The repository's own `.panoptes/checks.toml`.
    Override,
    /// A `package.json` script.
    PackageScripts,
    /// A `Cargo.toml` manifest.
    Cargo,
    /// A `Makefile` target.
    Makefile,
    /// A `pyproject.toml` that configures pytest.
    Pyproject,
    /// A `go.mod` module.
    GoMod,
}

/// The command that answers one claim, and where to run it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredCheck {
    /// The kind of claim this command answers.
    pub kind: CheckKind,
    /// The manifest family the command was read from.
    pub source: CheckSource,
    /// The command line, for example `pnpm run test`.
    pub command: String,
    /// Where to run it, relative to the repository root; `"."` at the root.
    pub directory: String,
}

/// The command that answers `request` in `tree`, or `None` when the
/// repository defines none and the claim stays unchecked.
pub fn discover(tree: &dyn FileTree, request: &CheckRequest) -> Option<DiscoveredCheck> {
    override_command(tree, request)
        .or_else(|| package_json_command(tree, request))
        .or_else(|| cargo_command(tree, request.kind))
        .or_else(|| makefile_command(tree, request.kind))
        .or_else(|| pyproject_command(tree, request.kind))
        .or_else(|| go_mod_command(tree, request.kind))
}

/// The repository's own answer, when it wrote one for this kind. The file
/// speaks for every scope: a repository that names its own command means it
/// for the whole claim.
fn override_command(tree: &dyn FileTree, request: &CheckRequest) -> Option<DiscoveredCheck> {
    let text = tree.read(OVERRIDE_PATH)?;
    let entries = parse_override(&text);
    let entry = entries.get(request.kind.name())?;
    if !entry.valid {
        return None;
    }
    let command = entry.command.as_deref()?.trim();
    if command.is_empty() {
        return None;
    }
    Some(DiscoveredCheck {
        kind: request.kind,
        source: CheckSource::Override,
        command: command.to_string(),
        directory: entry.directory.clone().unwrap_or_else(|| ".".to_string()),
    })
}

/// A `package.json` script, when a package the request names defines the
/// kind's script.
fn package_json_command(tree: &dyn FileTree, request: &CheckRequest) -> Option<DiscoveredCheck> {
    let path = package_path(tree, request.scope.as_deref())?;
    let manifest = read_json(tree, &path)?;
    let body = manifest
        .get("scripts")?
        .get(request.kind.script_name())?
        .as_str()?;
    if body.trim().is_empty() {
        return None;
    }
    let directory = parent(&path);
    let manager = package_manager(tree, &directory);
    Some(DiscoveredCheck {
        kind: request.kind,
        source: CheckSource::PackageScripts,
        command: format!("{} run {}", manager.program(), request.kind.script_name()),
        directory: display_directory(&directory),
    })
}

/// The manifest that answers an unscoped claim, or the one package whose
/// `name` or directory matches a scoped claim.
///
/// An unscoped claim uses the root package. When there is no root package and
/// exactly one package anywhere, that package is unambiguous and answers;
/// several of them are not, and the claim stays unchecked rather than running
/// one package's command as evidence for another's work.
fn package_path(tree: &dyn FileTree, scope: Option<&str>) -> Option<String> {
    let mut packages: Vec<String> = tree
        .paths_named("package.json")
        .into_iter()
        .filter(|path| !is_dependency_path(path))
        .collect();
    match scope {
        Some(scope) => {
            packages.retain(|path| package_answers_scope(tree, path, scope));
            // The shallowest match wins when one name is used at two depths,
            // and path order settles the rest, so the choice is stable.
            packages.sort_by_key(|path| (path.matches('/').count(), path.clone()));
            packages.into_iter().next()
        }
        None => {
            if tree.read("package.json").is_some() {
                return Some("package.json".to_string());
            }
            match packages.len() {
                1 => packages.into_iter().next(),
                _ => None,
            }
        }
    }
}

/// Whether the package at `path` is the one a claim's scope names: by its
/// directory (`packages/api` or just `api`), or by its `name` field
/// (`@acme/api` or `api`).
fn package_answers_scope(tree: &dyn FileTree, path: &str, scope: &str) -> bool {
    let directory = parent(path);
    if !directory.is_empty() && (directory == scope || file_name(&directory) == scope) {
        return true;
    }
    let Some(name) = read_json(tree, path).and_then(|manifest| {
        manifest
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
    }) else {
        return false;
    };
    name == scope || name.rsplit('/').next() == Some(scope)
}

/// Lockfiles in the order that settles a repository holding more than one.
/// The plan names pnpm, yarn, npm, then bun.
const LOCKFILES: [&str; 5] = [
    "pnpm-lock.yaml",
    "yarn.lock",
    "package-lock.json",
    "bun.lockb",
    "bun.lock",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PackageManager {
    Pnpm,
    Yarn,
    Npm,
    Bun,
}

impl PackageManager {
    fn program(self) -> &'static str {
        match self {
            PackageManager::Pnpm => "pnpm",
            PackageManager::Yarn => "yarn",
            PackageManager::Npm => "npm",
            PackageManager::Bun => "bun",
        }
    }

    fn from_lockfile(name: &str) -> Option<Self> {
        match name {
            "pnpm-lock.yaml" => Some(PackageManager::Pnpm),
            "yarn.lock" => Some(PackageManager::Yarn),
            "package-lock.json" => Some(PackageManager::Npm),
            "bun.lockb" | "bun.lock" => Some(PackageManager::Bun),
            _ => None,
        }
    }

    /// The manager a `packageManager` field names, such as `pnpm@9.12.0`.
    fn from_field(field: &str) -> Option<Self> {
        match field.split('@').next().unwrap_or(field) {
            "pnpm" => Some(PackageManager::Pnpm),
            "yarn" => Some(PackageManager::Yarn),
            "npm" => Some(PackageManager::Npm),
            "bun" => Some(PackageManager::Bun),
            _ => None,
        }
    }
}

/// The manager that runs a package's scripts: the nearest lockfile from the
/// package upwards (a workspace keeps one at its root), else the nearest
/// `packageManager` field, else npm, which every JavaScript repository has.
fn package_manager(tree: &dyn FileTree, directory: &str) -> PackageManager {
    let chain = ancestors(directory);
    for directory in &chain {
        for name in LOCKFILES {
            if tree.read(&join(directory, name)).is_some()
                && let Some(manager) = PackageManager::from_lockfile(name)
            {
                return manager;
            }
        }
    }
    for directory in &chain {
        let Some(text) = tree.read(&join(directory, "package.json")) else {
            continue;
        };
        let Some(field) = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|manifest| {
                manifest
                    .get("packageManager")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        else {
            continue;
        };
        if let Some(manager) = PackageManager::from_field(&field) {
            return manager;
        }
    }
    PackageManager::Npm
}

/// A `Cargo.toml` at the root makes the repository a crate or a workspace.
fn cargo_command(tree: &dyn FileTree, kind: CheckKind) -> Option<DiscoveredCheck> {
    let command = match kind {
        CheckKind::Tests => "cargo test",
        CheckKind::Build => "cargo build",
        CheckKind::Lint => "cargo clippy",
        CheckKind::Typecheck => return None,
    };
    tree.read("Cargo.toml")?;
    Some(DiscoveredCheck {
        kind,
        source: CheckSource::Cargo,
        command: command.to_string(),
        directory: ".".to_string(),
    })
}

/// A `Makefile` target at the root.
fn makefile_command(tree: &dyn FileTree, kind: CheckKind) -> Option<DiscoveredCheck> {
    let target = match kind {
        CheckKind::Tests | CheckKind::Build | CheckKind::Lint => kind.script_name(),
        CheckKind::Typecheck => return None,
    };
    let text = tree.read("Makefile")?;
    if !makefile_targets(&text).contains(target) {
        return None;
    }
    Some(DiscoveredCheck {
        kind,
        source: CheckSource::Makefile,
        command: format!("make {target}"),
        directory: ".".to_string(),
    })
}

/// The targets a `Makefile` defines. Recipe lines (indented), comments,
/// variable assignments and special targets (`.PHONY` and friends) define
/// nothing to run, so they are skipped.
fn makefile_targets(text: &str) -> BTreeSet<String> {
    let mut targets = BTreeSet::new();
    for line in text.lines() {
        if line.starts_with('\t') || line.trim_start().starts_with('#') {
            continue;
        }
        let Some(colon) = line.find(':') else {
            continue;
        };
        let (names, rest) = line.split_at(colon);
        if rest.starts_with(":=") || rest.starts_with("::=") || names.contains('=') {
            continue;
        }
        for name in names.split_whitespace() {
            let named = !name.is_empty()
                && !name.starts_with('.')
                && !name.contains('%')
                && !name.contains('$');
            if named
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            {
                targets.insert(name.to_string());
            }
        }
    }
    targets
}

/// A `pyproject.toml` runs pytest when it configures it; a Python project
/// that only declares a build backend or its dependencies gives no command.
fn pyproject_command(tree: &dyn FileTree, kind: CheckKind) -> Option<DiscoveredCheck> {
    if kind != CheckKind::Tests {
        return None;
    }
    let text = tree.read("pyproject.toml")?;
    let configured = text
        .lines()
        .filter_map(toml_section)
        .any(|section| section == "tool.pytest" || section.starts_with("tool.pytest."));
    if !configured {
        return None;
    }
    Some(DiscoveredCheck {
        kind,
        source: CheckSource::Pyproject,
        command: "pytest".to_string(),
        directory: ".".to_string(),
    })
}

/// A `go.mod` at the root makes the repository a Go module.
fn go_mod_command(tree: &dyn FileTree, kind: CheckKind) -> Option<DiscoveredCheck> {
    let command = match kind {
        CheckKind::Tests => "go test ./...",
        CheckKind::Build => "go build ./...",
        CheckKind::Lint | CheckKind::Typecheck => return None,
    };
    tree.read("go.mod")?;
    Some(DiscoveredCheck {
        kind,
        source: CheckSource::GoMod,
        command: command.to_string(),
        directory: ".".to_string(),
    })
}

/// One kind's entry in `.panoptes/checks.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OverrideEntry {
    command: Option<String>,
    directory: Option<String>,
    /// False when the entry is malformed. A malformed entry is ignored as a
    /// whole so a mistyped directory cannot move the command to the root.
    valid: bool,
}

/// Reads the subset of TOML the override file uses: `[section]` headers and
/// `key = "value"` lines. Everything else, including unknown sections and
/// keys, is ignored, and a value that is not a string is not an override.
fn parse_override(text: &str) -> BTreeMap<String, OverrideEntry> {
    let mut entries: BTreeMap<String, OverrideEntry> = BTreeMap::new();
    let mut section: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = toml_section(line) {
            section = Some(name);
            continue;
        }
        let Some(current) = section.as_deref() else {
            continue;
        };
        if CheckKind::from_name(current).is_none() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let Some(value) = toml_string(value) else {
            continue;
        };
        let entry = entries.entry(current.to_string()).or_insert(OverrideEntry {
            command: None,
            directory: None,
            valid: true,
        });
        match key.trim() {
            "command" => {
                let command = value.trim();
                if command.is_empty() {
                    entry.valid = false;
                } else {
                    entry.command = Some(command.to_string());
                }
            }
            "directory" => match relative_directory(&value) {
                Some(directory) => entry.directory = Some(directory),
                None => entry.valid = false,
            },
            _ => {}
        }
    }
    entries
}

/// The section name of a TOML table header line, if it is one. Array tables
/// (`[[...]]`) name no section this file uses.
fn toml_section(line: &str) -> Option<String> {
    let line = line.trim();
    let rest = line.strip_prefix('[')?;
    let end = rest.find(']')?;
    let name = rest[..end].trim();
    if name.is_empty() || name.starts_with('[') {
        return None;
    }
    Some(name.to_string())
}

/// The string a TOML value line holds, for the basic and literal forms this
/// file uses. Anything after the closing quote (a comment) is ignored.
fn toml_string(value: &str) -> Option<String> {
    let value = value.trim();
    let mut chars = value.chars();
    let quote = chars.next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for c in chars {
        if escaped {
            match c {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            }
            escaped = false;
        } else if c == '\\' && quote == '"' {
            escaped = true;
        } else if c == quote {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

/// A `directory` value that keeps the command inside the repository, or
/// `None` when it would leave it. `""` and `"."` both mean the root.
fn relative_directory(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value.strip_prefix("./").unwrap_or(value);
    let value = value.trim_end_matches('/');
    if value.is_empty() || value == "." {
        return Some(".".to_string());
    }
    if std::path::Path::new(value).is_absolute() {
        return None;
    }
    let inside = value
        .split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    inside.then(|| value.to_string())
}

/// The request's scope with the shapes a claim may quote it in removed.
fn normalized_scope(scope: &str) -> Option<String> {
    let scope = scope.trim();
    let scope = scope.strip_prefix("./").unwrap_or(scope);
    let scope = scope.trim_end_matches('/');
    if scope.is_empty() || scope == "." {
        return None;
    }
    Some(scope.to_string())
}

fn read_json(tree: &dyn FileTree, path: &str) -> Option<Value> {
    serde_json::from_str(&tree.read(path)?).ok()
}

/// The file name of a `/`-separated path.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The directory part of a `/`-separated path, empty at the root.
fn parent(path: &str) -> String {
    match path.rfind('/') {
        Some(index) => path[..index].to_string(),
        None => String::new(),
    }
}

fn join(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_string()
    } else {
        format!("{directory}/{name}")
    }
}

fn display_directory(directory: &str) -> String {
    if directory.is_empty() {
        ".".to_string()
    } else {
        directory.to_string()
    }
}

/// `directory` and then each parent, deepest first, ending at the root.
fn ancestors(directory: &str) -> Vec<String> {
    let mut chain = Vec::new();
    let mut current = directory.to_string();
    loop {
        chain.push(current.clone());
        match current.rfind('/') {
            Some(index) => current.truncate(index),
            None => {
                if !current.is_empty() {
                    chain.push(String::new());
                }
                break;
            }
        }
    }
    chain
}

/// Whether a path sits inside installed dependencies or git's own directory,
/// neither of which describes this repository.
fn is_dependency_path(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment == "node_modules" || segment == ".git")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree from path and body pairs, the shape a fixture reads in.
    fn tree(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        files
            .iter()
            .map(|(path, body)| (path.to_string(), body.to_string()))
            .collect()
    }

    const ALL_SCRIPTS: &str = r#"{
        "name": "app",
        "scripts": {
            "test": "jest",
            "build": "vite build",
            "lint": "eslint .",
            "typecheck": "tsc --noEmit"
        }
    }"#;

    const CARGO: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";

    fn request(kind: CheckKind, scope: Option<&str>) -> CheckRequest {
        CheckRequest::new(kind, scope)
    }

    fn check(tree: &BTreeMap<String, String>, kind: CheckKind) -> Option<DiscoveredCheck> {
        discover(tree, &request(kind, None))
    }

    fn command(tree: &BTreeMap<String, String>, kind: CheckKind) -> Option<String> {
        check(tree, kind).map(|found| found.command)
    }

    #[test]
    fn package_scripts_answer_every_kind_with_npm_without_a_lockfile() {
        let files = tree(&[("package.json", ALL_SCRIPTS)]);
        for kind in CheckKind::ALL {
            let found = check(&files, kind).expect("a script answers the kind");
            assert_eq!(found.source, CheckSource::PackageScripts);
            assert_eq!(found.command, format!("npm run {}", kind.script_name()));
            assert_eq!(found.directory, ".");
            assert_eq!(found.kind, kind);
        }
    }

    #[test]
    fn each_lockfile_selects_its_package_manager() {
        let cases = [
            ("pnpm-lock.yaml", "pnpm run test"),
            ("yarn.lock", "yarn run test"),
            ("package-lock.json", "npm run test"),
            ("bun.lockb", "bun run test"),
            ("bun.lock", "bun run test"),
        ];
        for (lockfile, expected) in cases {
            let files = tree(&[("package.json", ALL_SCRIPTS), (lockfile, "")]);
            assert_eq!(
                command(&files, CheckKind::Tests).as_deref(),
                Some(expected),
                "{lockfile} should select its package manager"
            );
        }
    }

    #[test]
    fn the_plans_lockfile_order_settles_a_repository_with_several() {
        let cases: [&[&str]; 4] = [
            &["pnpm-lock.yaml", "yarn.lock", "package-lock.json"],
            &["yarn.lock", "package-lock.json"],
            &["package-lock.json", "bun.lockb"],
            &["bun.lockb"],
        ];
        let expected = [
            "pnpm run test",
            "yarn run test",
            "npm run test",
            "bun run test",
        ];
        for (lockfiles, expected) in cases.iter().zip(expected) {
            let mut files = tree(&[("package.json", ALL_SCRIPTS)]);
            for lockfile in *lockfiles {
                files.insert((*lockfile).to_string(), String::new());
            }
            assert_eq!(command(&files, CheckKind::Tests).as_deref(), Some(expected));
        }
    }

    #[test]
    fn a_declared_package_manager_is_the_fallback_without_a_lockfile() {
        let declared = r#"{
            "name": "app",
            "packageManager": "pnpm@9.12.0",
            "scripts": { "test": "vitest" }
        }"#;
        let files = tree(&[("package.json", declared)]);
        assert_eq!(
            command(&files, CheckKind::Tests).as_deref(),
            Some("pnpm run test")
        );
    }

    #[test]
    fn a_lockfile_beats_the_declared_package_manager() {
        let declared = r#"{
            "name": "app",
            "packageManager": "npm@10.2.0",
            "scripts": { "test": "vitest" }
        }"#;
        let files = tree(&[("package.json", declared), ("pnpm-lock.yaml", "")]);
        assert_eq!(
            command(&files, CheckKind::Tests).as_deref(),
            Some("pnpm run test")
        );
    }

    #[test]
    fn a_nested_package_uses_the_lockfile_at_the_root() {
        let files = tree(&[
            ("packages/api/package.json", ALL_SCRIPTS),
            ("pnpm-lock.yaml", ""),
        ]);
        let found = discover(&files, &request(CheckKind::Tests, Some("api")))
            .expect("the api package answers");
        assert_eq!(found.command, "pnpm run test");
        assert_eq!(found.directory, "packages/api");
    }

    #[test]
    fn only_the_script_names_the_plan_fixes_are_discovered() {
        let scripts = r#"{
            "name": "app",
            "scripts": {
                "test:unit": "vitest run",
                "type-check": "tsc --noEmit",
                "lint:fix": "eslint --fix ."
            }
        }"#;
        let files = tree(&[("package.json", scripts)]);
        for kind in CheckKind::ALL {
            assert_eq!(check(&files, kind), None, "{} has no script", kind.name());
        }
    }

    #[test]
    fn a_script_with_an_empty_body_is_not_a_command() {
        let scripts = r#"{ "name": "app", "scripts": { "test": "   " } }"#;
        let files = tree(&[("package.json", scripts)]);
        assert_eq!(check(&files, CheckKind::Tests), None);
    }

    #[test]
    fn invalid_package_json_defines_no_commands() {
        let files = tree(&[("package.json", "{ not json")]);
        assert_eq!(check(&files, CheckKind::Tests), None);
    }

    #[test]
    fn cargo_manifest_answers_tests_build_and_lint() {
        let files = tree(&[("Cargo.toml", CARGO)]);
        assert_eq!(
            command(&files, CheckKind::Tests).as_deref(),
            Some("cargo test")
        );
        assert_eq!(
            command(&files, CheckKind::Build).as_deref(),
            Some("cargo build")
        );
        assert_eq!(
            command(&files, CheckKind::Lint).as_deref(),
            Some("cargo clippy")
        );
        assert_eq!(check(&files, CheckKind::Typecheck), None);
    }

    #[test]
    fn a_package_script_wins_over_cargo_for_the_same_kind() {
        let scripts = r#"{ "name": "app", "scripts": { "test": "jest" } }"#;
        let files = tree(&[("package.json", scripts), ("Cargo.toml", CARGO)]);
        assert_eq!(
            command(&files, CheckKind::Tests).as_deref(),
            Some("npm run test")
        );
        assert_eq!(
            command(&files, CheckKind::Build).as_deref(),
            Some("cargo build")
        );
    }

    #[test]
    fn makefile_targets_answer_tests_build_and_lint() {
        let makefile = "test:\n\ttrue\n\nbuild:\n\ttrue\n\nlint:\n\ttrue\n";
        let files = tree(&[("Makefile", makefile)]);
        assert_eq!(
            command(&files, CheckKind::Tests).as_deref(),
            Some("make test")
        );
        assert_eq!(
            command(&files, CheckKind::Build).as_deref(),
            Some("make build")
        );
        assert_eq!(
            command(&files, CheckKind::Lint).as_deref(),
            Some("make lint")
        );
        assert_eq!(check(&files, CheckKind::Typecheck), None);
    }

    #[test]
    fn a_makefile_variable_or_phony_line_is_not_a_target() {
        let makefile = "test := echo test\n.PHONY: test build lint\n";
        let files = tree(&[("Makefile", makefile)]);
        for kind in CheckKind::ALL {
            assert_eq!(check(&files, kind), None);
        }
    }

    #[test]
    fn a_makefile_recipe_line_is_not_a_target() {
        let makefile = "all:\n\techo test: ok\n";
        let files = tree(&[("Makefile", makefile)]);
        assert_eq!(check(&files, CheckKind::Tests), None);
    }

    #[test]
    fn pyproject_runs_pytest_when_a_pytest_section_is_configured() {
        let configured = "[tool.pytest.ini_options]\naddopts = \"-q\"\n";
        let files = tree(&[("pyproject.toml", configured)]);
        let found = check(&files, CheckKind::Tests).expect("pytest answers the tests claim");
        assert_eq!(found.source, CheckSource::Pyproject);
        assert_eq!(found.command, "pytest");
        assert_eq!(found.directory, ".");
    }

    #[test]
    fn pyproject_without_a_pytest_section_defines_no_command() {
        let dependencies_only = "[build-system]\nrequires = [\"hatchling\"]\n";
        let files = tree(&[("pyproject.toml", dependencies_only)]);
        for kind in CheckKind::ALL {
            assert_eq!(check(&files, kind), None);
        }
    }

    #[test]
    fn go_module_runs_go_test_and_go_build() {
        let files = tree(&[("go.mod", "module example.com/app\n")]);
        assert_eq!(
            command(&files, CheckKind::Tests).as_deref(),
            Some("go test ./...")
        );
        assert_eq!(
            command(&files, CheckKind::Build).as_deref(),
            Some("go build ./...")
        );
        assert_eq!(check(&files, CheckKind::Lint), None);
        assert_eq!(check(&files, CheckKind::Typecheck), None);
    }

    #[test]
    fn ecosystems_are_tried_in_the_plans_order() {
        let mut files = tree(&[
            ("package.json", ALL_SCRIPTS),
            ("Cargo.toml", CARGO),
            ("Makefile", "test:\n\ttrue\n"),
            ("pyproject.toml", "[tool.pytest.ini_options]\n"),
            ("go.mod", "module example.com/app\n"),
        ]);
        let order = [
            ("npm run test", "package.json"),
            ("cargo test", "Cargo.toml"),
            ("make test", "Makefile"),
            ("pytest", "pyproject.toml"),
            ("go test ./...", "go.mod"),
        ];
        for (expected, remove) in order {
            let found = check(&files, CheckKind::Tests).expect("a source answers");
            assert_eq!(found.command, expected);
            files.remove(remove);
        }
        assert_eq!(check(&files, CheckKind::Tests), None);
    }

    #[test]
    fn a_claim_no_manifest_answers_is_unchecked() {
        let files = tree(&[("README.md", "# App\n")]);
        for kind in CheckKind::ALL {
            assert_eq!(check(&files, kind), None);
        }
    }

    #[test]
    fn a_scoped_package_is_found_by_its_name_directory_or_path() {
        let api = r#"{
            "name": "@acme/api",
            "scripts": { "test": "vitest run" }
        }"#;
        let files = tree(&[("packages/api/package.json", api)]);
        for scope in ["api", "@acme/api", "packages/api", "./packages/api/"] {
            let found = discover(&files, &request(CheckKind::Tests, Some(scope)))
                .unwrap_or_else(|| panic!("scope {scope} should find the api package"));
            assert_eq!(found.directory, "packages/api");
            assert_eq!(found.command, "npm run test");
        }
    }

    #[test]
    fn a_scoped_claim_uses_the_package_the_scope_names() {
        let root = r#"{ "name": "root", "scripts": { "test": "jest" } }"#;
        let api = r#"{ "name": "@acme/api", "scripts": { "test": "vitest run" } }"#;
        let files = tree(&[("package.json", root), ("packages/api/package.json", api)]);
        let at_root = check(&files, CheckKind::Tests).expect("the root package answers");
        assert_eq!(at_root.directory, ".");
        let api = discover(&files, &request(CheckKind::Tests, Some("api")))
            .expect("the api package answers");
        assert_eq!(api.directory, "packages/api");
    }

    #[test]
    fn an_unscoped_claim_uses_the_root_package() {
        let nested = r#"{ "name": "api", "scripts": { "test": "vitest run" } }"#;
        let files = tree(&[
            ("package.json", ALL_SCRIPTS),
            ("packages/api/package.json", nested),
        ]);
        let found = check(&files, CheckKind::Tests).expect("the root package answers");
        assert_eq!(found.directory, ".");
    }

    #[test]
    fn an_unscoped_claim_uses_the_only_nested_package() {
        let files = tree(&[("packages/api/package.json", ALL_SCRIPTS)]);
        let found = check(&files, CheckKind::Tests).expect("the only package answers");
        assert_eq!(found.directory, "packages/api");
    }

    #[test]
    fn an_unscoped_claim_with_several_nested_packages_is_unchecked() {
        let files = tree(&[
            ("packages/api/package.json", ALL_SCRIPTS),
            ("packages/web/package.json", ALL_SCRIPTS),
        ]);
        assert_eq!(check(&files, CheckKind::Tests), None);
    }

    #[test]
    fn an_unscoped_claim_ignores_a_package_inside_node_modules() {
        let files = tree(&[("node_modules/left-pad/package.json", ALL_SCRIPTS)]);
        assert_eq!(check(&files, CheckKind::Tests), None);
    }

    #[test]
    fn a_scope_that_matches_no_package_falls_back_to_whole_repo_manifests() {
        let files = tree(&[("package.json", ALL_SCRIPTS), ("Cargo.toml", CARGO)]);
        let found = discover(&files, &request(CheckKind::Tests, Some("web")))
            .expect("the Rust repository still answers");
        assert_eq!(found.command, "cargo test");
        assert_eq!(found.directory, ".");

        let package_only = tree(&[("package.json", ALL_SCRIPTS)]);
        assert_eq!(
            discover(&package_only, &request(CheckKind::Tests, Some("web"))),
            None
        );
    }

    #[test]
    fn a_scoped_package_falls_back_for_a_kind_it_does_not_define() {
        let api = r#"{ "name": "api", "scripts": { "test": "vitest run" } }"#;
        let files = tree(&[("packages/api/package.json", api), ("Cargo.toml", CARGO)]);
        let tests = discover(&files, &request(CheckKind::Tests, Some("api"))).expect("api test");
        assert_eq!(tests.command, "npm run test");
        let lint = discover(&files, &request(CheckKind::Lint, Some("api"))).expect("cargo lint");
        assert_eq!(lint.command, "cargo clippy");
    }

    #[test]
    fn a_scope_matches_the_last_segment_of_a_deep_package_directory() {
        let files = tree(&[("packages/tools/api/package.json", ALL_SCRIPTS)]);
        let found = discover(&files, &request(CheckKind::Tests, Some("api")))
            .expect("the deep package answers");
        assert_eq!(found.directory, "packages/tools/api");
    }

    #[test]
    fn an_override_file_replaces_discovery_for_the_kinds_it_names() {
        let override_file = "[tests]\ncommand = \"make check\"\n";
        let files = tree(&[
            ("package.json", ALL_SCRIPTS),
            (OVERRIDE_PATH, override_file),
        ]);
        let tests = check(&files, CheckKind::Tests).expect("the override answers");
        assert_eq!(tests.source, CheckSource::Override);
        assert_eq!(tests.command, "make check");
        assert_eq!(tests.directory, ".");
        let build = check(&files, CheckKind::Build).expect("the script answers");
        assert_eq!(build.source, CheckSource::PackageScripts);
    }

    #[test]
    fn an_override_runs_in_its_directory() {
        let override_file =
            "[tests]\ncommand = \"pnpm run test:ci\"\ndirectory = \"packages/api\"\n";
        let files = tree(&[(OVERRIDE_PATH, override_file)]);
        let found = check(&files, CheckKind::Tests).expect("the override answers");
        assert_eq!(found.command, "pnpm run test:ci");
        assert_eq!(found.directory, "packages/api");
    }

    #[test]
    fn an_override_applies_to_every_scope() {
        let override_file = "[lint]\ncommand = \"make lint\"\n";
        let files = tree(&[(OVERRIDE_PATH, override_file), ("Cargo.toml", CARGO)]);
        for scope in [None, Some("api"), Some("web")] {
            let found = discover(&files, &request(CheckKind::Lint, scope))
                .expect("the override answers every scope");
            assert_eq!(found.source, CheckSource::Override);
            assert_eq!(found.command, "make lint");
        }
    }

    #[test]
    fn an_override_without_a_known_kind_section_changes_nothing() {
        let override_file = "[coverage]\ncommand = \"make coverage\"\n";
        let files = tree(&[
            ("package.json", ALL_SCRIPTS),
            (OVERRIDE_PATH, override_file),
        ]);
        let found = check(&files, CheckKind::Tests).expect("the script answers");
        assert_eq!(found.source, CheckSource::PackageScripts);
    }

    #[test]
    fn a_malformed_override_changes_nothing() {
        let malformed = [
            "not toml at all",
            "[tests]\ncommand = \"unterminated\n",
            "[tests]\ncommand = \"make check\"\ndirectory = \"../outside\"\n",
            "[tests]\ncommand = \"make check\"\ndirectory = \"/tmp\"\n",
            "[tests]\ncommand = \"\"\n",
            "[tests]\ndirectory = \"packages/api\"\n",
        ];
        for override_file in malformed {
            let files = tree(&[
                ("package.json", ALL_SCRIPTS),
                (OVERRIDE_PATH, override_file),
            ]);
            let found = check(&files, CheckKind::Tests)
                .unwrap_or_else(|| panic!("discovery should answer for {override_file:?}"));
            assert_eq!(
                found.source,
                CheckSource::PackageScripts,
                "{override_file:?} should not override"
            );
        }
    }

    #[test]
    fn an_empty_override_changes_nothing() {
        let files = tree(&[("package.json", ALL_SCRIPTS), (OVERRIDE_PATH, "")]);
        let found = check(&files, CheckKind::Tests).expect("the script answers");
        assert_eq!(found.source, CheckSource::PackageScripts);
    }

    #[test]
    fn an_override_reads_literal_strings_and_ignores_trailing_comments() {
        let override_file =
            "[tests]\ncommand = 'make check'   # the CI target\ndirectory = './packages/api/'\n";
        let files = tree(&[(OVERRIDE_PATH, override_file)]);
        let found = check(&files, CheckKind::Tests).expect("the override answers");
        assert_eq!(found.command, "make check");
        assert_eq!(found.directory, "packages/api");
    }

    #[test]
    fn a_scope_quoted_as_a_path_is_normalized() {
        let files = tree(&[("packages/api/package.json", ALL_SCRIPTS)]);
        let request = CheckRequest::new(CheckKind::Tests, Some("  ./packages/api/  "));
        assert_eq!(request.scope(), Some("packages/api"));
        let found = discover(&files, &request).expect("the package answers");
        assert_eq!(found.directory, "packages/api");

        assert_eq!(
            CheckRequest::new(CheckKind::Tests, Some("./")).scope(),
            None
        );
        assert_eq!(CheckRequest::new(CheckKind::Tests, None).scope(), None);
    }
}

#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::*;
    use crate::test_support::arb_check_tree;

    fn tree_request(kind: CheckKind, scope: Option<&str>) -> CheckRequest {
        CheckRequest::new(kind, scope)
    }

    /// The override file that answers `kind` with `command` at the root.
    fn tree_with_override(kind: CheckKind, command: &str) -> String {
        format!("[{}]\ncommand = \"{}\"\n", kind.name(), command.trim())
    }

    fn case_config() -> proptest::test_runner::Config {
        proptest::test_runner::Config {
            cases: 64,
            ..proptest::test_runner::Config::default()
        }
    }

    proptest! {
        #![proptest_config(case_config())]

        #[test]
        fn a_discovered_command_answers_the_requested_kind(
            files in arb_check_tree(),
            kind in prop::sample::select(CheckKind::ALL.to_vec()),
            scope in prop::option::of("[a-z]{2,6}"),
        ) {
            if let Some(found) = discover(&files, &tree_request(kind, scope.as_deref())) {
                prop_assert_eq!(found.kind, kind);
                prop_assert!(!found.command.trim().is_empty());
                prop_assert!(found.directory == "." || !found.directory.starts_with('/'));
            }
        }

        #[test]
        fn unrelated_files_never_change_discovery(
            files in arb_check_tree(),
            extra_path in "[a-z]{1,6}/[a-z]{1,6}\\.txt",
            extra_body in ".*",
        ) {
            let mut extended = files.clone();
            extended.insert(extra_path, extra_body);
            for kind in CheckKind::ALL {
                let request = tree_request(kind, None);
                prop_assert_eq!(
                    discover(&extended, &request),
                    discover(&files, &request),
                    "an unrelated file changed {} discovery",
                    kind.name()
                );
            }
        }

        #[test]
        fn a_package_script_comes_from_the_package_that_defines_it(
            files in arb_check_tree(),
            kind in prop::sample::select(CheckKind::ALL.to_vec()),
            scope in prop::option::of("[a-z]{2,6}"),
        ) {
            let Some(found) = discover(&files, &tree_request(kind, scope.as_deref())) else {
                return Ok(());
            };
            if found.source != CheckSource::PackageScripts {
                return Ok(());
            }
            let manifest = if found.directory == "." {
                "package.json".to_string()
            } else {
                join(&found.directory, "package.json")
            };
            let parsed: Value = serde_json::from_str(
                &files.read(&manifest).expect("the chosen manifest is in the tree"),
            ).expect("a chosen package.json parses");
            let script = parsed.get("scripts")
                .and_then(|scripts| scripts.get(kind.script_name()))
                .and_then(Value::as_str);
            prop_assert!(
                script.is_some_and(|body| !body.trim().is_empty()),
                "{} names a {} script its manifest does not define",
                found.command, kind.script_name()
            );
        }

        #[test]
        fn arbitrary_manifest_contents_never_break_discovery(
            manifest_text in any::<String>(),
            override_text in any::<String>(),
            kind in prop::sample::select(CheckKind::ALL.to_vec()),
            scope in prop::option::of("[a-z]{2,6}"),
        ) {
            let mut files = BTreeMap::new();
            for path in ["package.json", "Cargo.toml", "Makefile", "pyproject.toml", "go.mod"] {
                files.insert(path.to_string(), manifest_text.clone());
            }
            files.insert(OVERRIDE_PATH.to_string(), override_text);
            if let Some(found) = discover(&files, &tree_request(kind, scope.as_deref())) {
                prop_assert!(!found.command.trim().is_empty());
                prop_assert!(!found.directory.starts_with('/'));
            }
        }

        #[test]
        fn an_override_command_always_wins(
            files in arb_check_tree(),
            kind in prop::sample::select(CheckKind::ALL.to_vec()),
            scope in prop::option::of("[a-z]{2,6}"),
            command in "[a-z][a-z0-9 ._-]{1,30}",
        ) {
            let mut files = files;
            files.insert(OVERRIDE_PATH.to_string(), tree_with_override(kind, &command));
            let found = discover(&files, &tree_request(kind, scope.as_deref()))
                .expect("an override answers its kind for every scope");
            prop_assert_eq!(found.source, CheckSource::Override);
            prop_assert_eq!(found.command.as_str(), command.trim());
            prop_assert_eq!(found.directory, ".");
        }
    }
}
