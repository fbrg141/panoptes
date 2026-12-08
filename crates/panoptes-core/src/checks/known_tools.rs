//! Names and categories for well-known check commands.
//!
//! A static table matched on a command's leading words, after the launcher
//! in front of the tool (`npx`, `uv run`, `python -m`, ...) is set aside.
//! The first matching row wins, so longer prefixes come before shorter ones.

use crate::model::Category;
use Category::{Build, History, Security, Style, Tests, Types};

/// One row of the table: the words a command starts with and how its card
/// reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownTool {
    /// The leading words, e.g. `["cargo", "clippy"]`.
    pub words: &'static [&'static str],
    /// The card's name.
    pub name: &'static str,
    /// The board column.
    pub category: Category,
    /// One sentence on what the tool checks.
    pub what: &'static str,
}

const fn tool(
    words: &'static [&'static str],
    name: &'static str,
    category: Category,
    what: &'static str,
) -> KnownTool {
    KnownTool {
        words,
        name,
        category,
        what,
    }
}

/// Every known tool, most specific prefix first.
pub const KNOWN_TOOLS: &[KnownTool] = &[
    tool(&["cargo", "fmt"], "rustfmt", Style, "Formatting."),
    tool(&["rustfmt"], "rustfmt", Style, "Formatting."),
    tool(
        &["cargo", "clippy"],
        "clippy",
        Style,
        "Lints; warnings are errors.",
    ),
    tool(&["cargo", "test"], "rust tests", Tests, "The Rust tests."),
    tool(
        &["cargo", "nextest"],
        "rust tests",
        Tests,
        "The Rust tests.",
    ),
    tool(
        &["cargo", "build"],
        "cargo build",
        Build,
        "Builds the crates.",
    ),
    tool(
        &["cargo", "check"],
        "cargo check",
        Types,
        "Rust type checking.",
    ),
    tool(
        &["cargo", "audit"],
        "cargo audit",
        Security,
        "RustSec advisories in Cargo.lock.",
    ),
    tool(
        &["cargo", "deny"],
        "cargo deny",
        Security,
        "Dependency advisories and licenses.",
    ),
    tool(&["eslint"], "eslint", Style, "JavaScript lints."),
    tool(&["prettier"], "prettier", Style, "Formatting."),
    tool(&["biome"], "biome", Style, "Lints and formatting."),
    tool(&["tsc"], "tsc", Types, "TypeScript type checking."),
    tool(&["jest"], "jest", Tests, "The Jest tests."),
    tool(&["vitest"], "vitest", Tests, "The Vitest tests."),
    tool(
        &["node", "--test"],
        "node tests",
        Tests,
        "Node's built-in test runner.",
    ),
    tool(&["pytest"], "pytest", Tests, "The Python tests."),
    tool(&["go", "test"], "go tests", Tests, "The Go tests."),
    tool(&["go", "vet"], "go vet", Style, "Suspicious Go constructs."),
    tool(
        &["go", "build"],
        "go build",
        Build,
        "Builds the Go packages.",
    ),
    tool(&["gofmt"], "gofmt", Style, "Formatting."),
    tool(&["golangci-lint"], "golangci-lint", Style, "Go lints."),
    tool(&["ruff", "format"], "ruff-format", Style, "Formatting."),
    tool(&["ruff-format"], "ruff-format", Style, "Formatting."),
    tool(&["ruff"], "ruff", Style, "Python lints."),
    tool(&["mypy"], "mypy", Types, "Python type checking."),
    tool(&["black"], "black", Style, "Formatting."),
    tool(
        &["gitleaks", "protect"],
        "gitleaks",
        Security,
        "Secrets in staged changes.",
    ),
    tool(
        &["gitleaks"],
        "gitleaks",
        Security,
        "Secrets in the history.",
    ),
    tool(
        &["npm", "audit"],
        "npm audit",
        Security,
        "npm advisories in the lockfile.",
    ),
    tool(
        &["commitlint"],
        "commitlint",
        History,
        "Commit message format.",
    ),
];

/// Launchers that run the tool named after them.
const LAUNCHERS: &[&[&str]] = &[
    &["npx"],
    &["bunx"],
    &["pnpm", "exec"],
    &["pnpm", "dlx"],
    &["yarn", "dlx"],
    &["bun", "x"],
    &["uv", "run"],
    &["poetry", "run"],
    &["python", "-m"],
    &["python3", "-m"],
];

/// The command's words with any launcher in front of the tool removed, with
/// its flags: `npx --no -- commitlint --edit` gives `commitlint --edit`.
pub fn tool_words(command: &str) -> Vec<&str> {
    let mut words: Vec<&str> = command.split_whitespace().collect();
    while let Some(launcher) = LAUNCHERS.iter().find(|l| words.starts_with(l)) {
        words.drain(..launcher.len());
        while words.first().is_some_and(|w| w.starts_with('-')) {
            words.remove(0);
        }
    }
    words
}

/// The known tool a normalized command runs, if any.
pub fn lookup(command: &str) -> Option<&'static KnownTool> {
    let words = tool_words(command);
    KNOWN_TOOLS
        .iter()
        .find(|tool| words.starts_with(tool.words))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(command: &str) -> (&'static str, Category, &'static str) {
        let tool = lookup(command).unwrap();
        (tool.name, tool.category, tool.what)
    }

    #[test]
    fn the_panoptes_commands_read_as_the_plan_says() {
        assert_eq!(
            row("cargo fmt --all --check"),
            ("rustfmt", Style, "Formatting.")
        );
        assert_eq!(
            row("cargo clippy --workspace -- -D warnings"),
            ("clippy", Style, "Lints; warnings are errors.")
        );
        assert_eq!(
            row("cargo test --workspace"),
            ("rust tests", Tests, "The Rust tests.")
        );
        assert_eq!(
            row("node --test a.test.js"),
            ("node tests", Tests, "Node's built-in test runner.")
        );
        assert_eq!(
            row("gitleaks protect --staged"),
            ("gitleaks", Security, "Secrets in staged changes.")
        );
        assert_eq!(
            row("cargo audit"),
            ("cargo audit", Security, "RustSec advisories in Cargo.lock.")
        );
    }

    #[test]
    fn launchers_are_looked_through_and_specific_rows_win() {
        assert_eq!(row("npx --no -- commitlint --edit").0, "commitlint");
        assert_eq!(row("python -m pytest -q").0, "pytest");
        assert_eq!(row("uv run mypy src").0, "mypy");
        assert_eq!(row("ruff format --check").0, "ruff-format");
        assert_eq!(row("ruff check .").0, "ruff");
        assert_eq!(row("go vet ./...").0, "go vet");
        assert_eq!(row("npx tsc --noEmit").1, Types);
        assert_eq!(lookup("node script.js"), None);
        assert_eq!(lookup("cargofmt"), None);
    }

    #[test]
    fn the_plans_minimum_tools_are_all_known() {
        for command in [
            "rustfmt",
            "eslint .",
            "prettier -c .",
            "biome check",
            "tsc",
            "jest",
            "vitest run",
            "pytest",
            "go test ./...",
            "ruff check",
            "mypy .",
            "gitleaks detect",
            "npm audit",
            "commitlint",
            "cargo build",
            "golangci-lint run",
            "black .",
        ] {
            assert!(lookup(command).is_some(), "{command}");
        }
    }
}
