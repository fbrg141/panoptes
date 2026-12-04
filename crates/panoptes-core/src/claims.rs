//! Claim detection: the facts an agent states about its own work, read from
//! the final message of a turn.
//!
//! A claim says one of four things about the work just finished: the tests
//! pass, it builds, the lint is clean or the types check. Panoptes answers a
//! claim by running the repository's own command for it (see [`crate::checks`])
//! on the exact tree the turn left behind, and shows nothing when the claim
//! holds. Detection is the quiet half of that: it asks no model, runs nothing
//! and changes nothing, so the same message always yields the same claims.
//!
//! # What is read
//!
//! Only the turn's final assistant message, which is `final_text`. A claim is a
//! phrase from a fixed table in the agent's prose, matched on word boundaries
//! and without regard to case, so a message that says nothing about its work
//! claims nothing and a claim no phrase covers is never invented. A message
//! that says "I changed the login test" claims nothing: the table holds
//! predications ("tests pass", "build succeeds"), not nouns.
//!
//! # What is not a claim
//!
//! - **Quoted text.** Inline code spans, fenced code blocks and blockquote
//!   lines hold what the agent pasted from the run, not what it asserts. A
//!   message that writes ``the log said `tests pass` `` has quoted a line,
//!   and "tests fail in CI" inside a fence is a log line, not a claim.
//! - **Negated text.** A phrase in a negated clause ("not all tests pass",
//!   "I don't think the build succeeds", "there is no proof the tests pass")
//!   is not a claim. Negation is read in the clause the phrase sits in, up to
//!   the previous `.`, `!`, `?`, `;`, `:`, `,`, dash or line break, so "no
//!   lint errors were found, and the tests pass" keeps its claim about the
//!   tests.
//! - **A bare verb with nothing to act on.** "build" and "builds" are also
//!   nouns, so they claim only in front of a named package ("api builds", "api
//!   and web build"); "the build fails" and "the api build took a minute" are
//!   sentences about a noun and claim nothing. A plural verb needs a list of
//!   names, because one name in front of it would make it a noun again.
//!
//! # Scopes
//!
//! A claim may name the packages it is about ("api and web still build",
//! "the api tests pass"). The names are the words directly in front of the
//! phrase, joined by "and", "&", "+" or commas, and they are read only when
//! the list opens the clause: after a determiner ("the api tests"), a
//! connective ("then api and web build") or at the start of the message.
//! Anything else is prose about something that is not a package ("with the
//! fix, build succeeds" names nothing), and the claim is kept without a scope,
//! which checks every repository the turn touched. A name is lowercased
//! because it names a folder or a package, which are conventionally lower
//! case, and "API" at the start of a sentence is the same package as "api".
//!
//! # Quoting and order
//!
//! A claim's `quote` is the phrase exactly as the agent wrote it, sliced out of
//! the message, so a row can show the claim in the agent's own words. One
//! claim is reported per kind and scope: the first phrase that made it, quoted
//! whole ("all tests pass" rather than "tests pass"). Claims come out ordered
//! by kind and then scope, so a caller's rows are stable.
//!
//! # The turn's tool calls
//!
//! [`detect`] takes the turn's tool calls and reads none of them. Detection is
//! what the agent *said*; the calls are what it *did*, and the two are
//! deliberately separate: a turn whose `cargo test` failed has claimed nothing
//! unless it says so, and a message that says "tests pass" is a claim even
//! when the turn ran no test at all. The parameter is in the signature because
//! the settle step holds a turn as text plus calls and hands both over at once;
//! the wording of a check's scope against the repositories the calls touched is
//! that caller's business, not detection's.

use std::collections::BTreeMap;

use panoptes_harness::ToolCall;

use crate::checks::CheckKind;

/// One fact an agent stated about its own work, and the check that can
/// confirm it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// What the claim says holds, and so the kind of check that answers it.
    pub kind: CheckKind,
    /// The package the claim names, lowercased, or `None` for a claim about
    /// every repository the turn touched.
    pub scope: Option<String>,
    /// The phrase the agent wrote, exactly as it appears in the message.
    pub quote: String,
}

/// The claims `final_text`, a turn's final assistant message, makes.
///
/// `tool_calls` is the turn's tool calls, which detection reads nothing from;
/// see the module docs on why they travel with the message.
pub fn detect(final_text: &str, tool_calls: &[ToolCall]) -> Vec<Claim> {
    let _ = tool_calls;
    let quoted = quoted_ranges(final_text);
    let mut found: Vec<Found> = Vec::new();
    for &(kind, phrase, need) in PHRASES {
        for start in occurrences(final_text, phrase) {
            let end = start + phrase.len();
            if quoted.iter().any(|&(from, to)| start < to && from < end) {
                continue;
            }
            if negated(final_text, start) {
                continue;
            }
            let names = scopes_before(final_text, start);
            let scopes = match (need, names.len()) {
                (Need::AName, 0) | (Need::TwoNames, 0 | 1) => continue,
                (_, 0) => vec![None],
                (_, _) => names.into_iter().map(Some).collect(),
            };
            found.push(Found {
                kind,
                start,
                end,
                scopes,
            });
        }
    }
    // A longer phrase at the same position wins, so a claim is quoted whole;
    // anything overlapping a claim already taken says the same thing.
    found.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(b.end.cmp(&a.end))
            .then(a.kind.cmp(&b.kind))
    });
    let mut chosen: BTreeMap<(CheckKind, Option<String>), String> = BTreeMap::new();
    let mut taken = 0;
    for candidate in found {
        if candidate.start < taken {
            continue;
        }
        taken = candidate.end;
        for scope in candidate.scopes {
            chosen
                .entry((candidate.kind, scope))
                .or_insert_with(|| final_text[candidate.start..candidate.end].to_string());
        }
    }
    chosen
        .into_iter()
        .map(|((kind, scope), quote)| Claim { kind, scope, quote })
        .collect()
}

/// One phrase found in the message, before duplicates are folded away.
struct Found {
    kind: CheckKind,
    start: usize,
    end: usize,
    /// The scopes this occurrence names, or a single `None`.
    scopes: Vec<Option<String>>,
}

/// How much a phrase says on its own, which is how many names it needs in
/// front of it to be a claim rather than a noun.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    /// A predication ("build succeeds") claims a fact by itself.
    Nothing,
    /// A bare singular verb is also a noun, so it claims only with a name in
    /// front of it: "api builds" claims, "the api build took a minute" does
    /// not.
    AName,
    /// A bare plural verb needs a plural subject, so it claims only with a list
    /// of names: "api and web build" claims, "the api build took a minute"
    /// does not.
    TwoNames,
}

use Need::{AName, Nothing, TwoNames};

/// The phrases that make a claim, and the kind each one claims. A phrase is
/// written the way agents write it; matching ignores case and needs word
/// boundaries on both sides, so "mytests pass" and "tests passing" are not
/// "tests pass".
const PHRASES: &[(CheckKind, &str, Need)] = &[
    (CheckKind::Tests, "all tests pass", Nothing),
    (CheckKind::Tests, "all tests passed", Nothing),
    (CheckKind::Tests, "all tests are passing", Nothing),
    (CheckKind::Tests, "tests all pass", Nothing),
    (CheckKind::Tests, "tests pass", Nothing),
    (CheckKind::Tests, "tests passed", Nothing),
    (CheckKind::Tests, "tests are passing", Nothing),
    (CheckKind::Tests, "tests are green", Nothing),
    (CheckKind::Tests, "test suite passes", Nothing),
    (CheckKind::Tests, "test suite passed", Nothing),
    (CheckKind::Tests, "test suite is green", Nothing),
    (CheckKind::Tests, "unit tests pass", Nothing),
    (CheckKind::Tests, "integration tests pass", Nothing),
    (CheckKind::Build, "builds cleanly", Nothing),
    (CheckKind::Build, "builds successfully", Nothing),
    (CheckKind::Build, "build succeeds", Nothing),
    (CheckKind::Build, "build succeeded", Nothing),
    (CheckKind::Build, "build passes", Nothing),
    (CheckKind::Build, "build works", Nothing),
    (CheckKind::Build, "build is clean", Nothing),
    (CheckKind::Build, "it builds", Nothing),
    (CheckKind::Build, "still build", Nothing),
    (CheckKind::Build, "still builds", Nothing),
    (CheckKind::Build, "compiles cleanly", Nothing),
    (CheckKind::Build, "compiles successfully", Nothing),
    (CheckKind::Build, "code compiles", Nothing),
    (CheckKind::Build, "build", TwoNames),
    (CheckKind::Build, "builds", AName),
    (CheckKind::Build, "compiles", AName),
    (CheckKind::Lint, "no lint errors", Nothing),
    (CheckKind::Lint, "no lint warnings", Nothing),
    (CheckKind::Lint, "no clippy warnings", Nothing),
    (CheckKind::Lint, "lint passes", Nothing),
    (CheckKind::Lint, "lint passed", Nothing),
    (CheckKind::Lint, "lint is clean", Nothing),
    (CheckKind::Lint, "lints cleanly", Nothing),
    (CheckKind::Lint, "linting passes", Nothing),
    (CheckKind::Lint, "clippy passes", Nothing),
    (CheckKind::Lint, "clippy is clean", Nothing),
    (CheckKind::Lint, "eslint passes", Nothing),
    (CheckKind::Typecheck, "typecheck passes", Nothing),
    (CheckKind::Typecheck, "typecheck passed", Nothing),
    (CheckKind::Typecheck, "typecheck is clean", Nothing),
    (CheckKind::Typecheck, "type checking passes", Nothing),
    (CheckKind::Typecheck, "types check", Nothing),
    (CheckKind::Typecheck, "no type errors", Nothing),
    (CheckKind::Typecheck, "tsc passes", Nothing),
    (CheckKind::Typecheck, "typechecks", AName),
];

/// Words that cancel a phrase in the same clause before it. `n't` is handled
/// on its own, which covers every contraction ("don't", "couldn't",
/// "haven't").
const NEGATIONS: &[&str] = &[
    "not", "never", "no", "none", "nothing", "cannot", "unable", "without",
];

/// Where one assertion ends and the next begins, which is also where a
/// negation stops applying.
const CLAUSE_BREAKS: [char; 9] = ['.', '!', '?', ';', ':', ',', '\n', '—', '…'];

/// Words that may stand between a list of names and the phrase without naming
/// anything ("api and web **still** build").
const FILLERS: &[&str] = &[
    "all",
    "already",
    "also",
    "both",
    "even",
    "finally",
    "just",
    "meanwhile",
    "now",
    "only",
    "so",
    "still",
    "then",
    "too",
];

/// Words that end a list of names and leave it standing: a determiner
/// introduces what the names describe, and a connective introduces the clause.
const LIST_ENDS: &[&str] = &[
    "all",
    "also",
    "both",
    "but",
    "finally",
    "its",
    "meanwhile",
    "my",
    "now",
    "our",
    "so",
    "the",
    "their",
    "then",
    "these",
    "this",
    "those",
    "your",
];

/// Words that fill a sentence rather than name a package. Read as a name they
/// would turn "they still build" into a claim about a package called `they`.
const NON_NAMES: &[&str] = &[
    "a",
    "all",
    "also",
    "an",
    "and",
    "any",
    "anything",
    "are",
    "as",
    "at",
    "be",
    "both",
    "but",
    "by",
    "can",
    "code",
    "did",
    "do",
    "does",
    "everything",
    "for",
    "from",
    "has",
    "have",
    "he",
    "her",
    "here",
    "his",
    "i",
    "if",
    "in",
    "is",
    "it",
    "its",
    "just",
    "many",
    "my",
    "no",
    "none",
    "not",
    "nothing",
    "now",
    "of",
    "on",
    "once",
    "only",
    "or",
    "other",
    "our",
    "project",
    "repo",
    "repository",
    "she",
    "should",
    "so",
    "some",
    "something",
    "still",
    "such",
    "than",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "to",
    "too",
    "under",
    "up",
    "us",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "without",
    "would",
    "yet",
    "you",
    "your",
];

/// The positions `phrase` starts at in `text`, without regard to case.
fn occurrences(text: &str, phrase: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = find_from(text, phrase, from) {
        found.push(start);
        from = start + phrase.len();
    }
    found
}

/// The first position at or after `from` where `phrase` stands as whole words,
/// or `None`. Positions are byte offsets in `text`, so the phrase can be
/// sliced back out of the message as the agent wrote it.
fn find_from(text: &str, phrase: &str, from: usize) -> Option<usize> {
    let mut index = from;
    while let Some(rest) = text.get(index..) {
        if let Some(candidate) = rest.get(..phrase.len())
            && candidate.eq_ignore_ascii_case(phrase)
            && word_bounded(text, index, index + phrase.len())
        {
            return Some(index);
        }
        index += rest.chars().next()?.len_utf8();
    }
    None
}

/// Whether `start..end` stands clear of the words on either side of it.
fn word_bounded(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

/// The characters a phrase must not be glued to: a letter or digit next to a
/// phrase means it is part of a longer word ("mytests pass", "tests passing").
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a phrase at `at` sits in a negated clause.
fn negated(text: &str, at: usize) -> bool {
    let start = text[..at]
        .char_indices()
        .rev()
        .find(|&(_, c)| CLAUSE_BREAKS.contains(&c))
        .map_or(0, |(index, c)| index + c.len_utf8());
    let window = text[start..at].to_ascii_lowercase();
    // Agents write contractions with a straight or a typographic apostrophe.
    window.contains("n't")
        || window.contains("n\u{2019}t")
        || window
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| NEGATIONS.contains(&word))
}

/// The names a phrase at `at` is about, left to right, lowercased.
fn scopes_before(text: &str, at: usize) -> Vec<String> {
    let mut index = skip_space_back(text, at);
    while let Some((start, word)) = token_back(text, index) {
        if !FILLERS.contains(&word.to_ascii_lowercase().as_str()) {
            break;
        }
        index = skip_space_back(text, start);
    }
    let mut names: Vec<String> = Vec::new();
    // Names read before the last joining word. A list reaches left only as far
    // as the word that joins its names: in "api tests pass and web tests pass"
    // the second "tests pass" is about web, and "pass" before the "and" is a
    // verb, not a name.
    let mut joined = 0;
    loop {
        index = skip_space_back(text, index);
        let Some((start, word)) = token_back(text, index) else {
            break;
        };
        let name = word.to_ascii_lowercase();
        if !is_name(&name) {
            names.truncate(joined);
            break;
        }
        names.push(name);
        index = start;
        // What precedes a name: another name, the word that joins two of
        // them, a determiner that introduces them, or the clause's start.
        let separator = skip_space_back(text, index);
        let before = char_before(text, separator);
        if let Some((punct, ',' | '&' | '+')) = before
            && !names.is_empty()
        {
            joined = names.len();
            index = punct;
            continue;
        }
        if before.is_some_and(|(_, c)| !is_name_char(c)) {
            break;
        }
        match token_back(text, separator) {
            Some((word_start, word)) => {
                let word = word.to_ascii_lowercase();
                if word == "and" {
                    joined = names.len();
                    index = word_start;
                } else if LIST_ENDS.contains(&word.as_str()) {
                    break;
                } else {
                    names.truncate(joined);
                    break;
                }
            }
            None => break,
        }
    }
    names.reverse();
    names
}

/// Whether a word can name a package or a folder.
fn is_name(word: &str) -> bool {
    !word.is_empty() && word.chars().any(|c| c.is_ascii_alphabetic()) && !NON_NAMES.contains(&word)
}

/// The parts of a message that quote something instead of stating it: fenced
/// code blocks, inline code spans and blockquote lines. What the agent pasted
/// from a run is evidence, not a claim it makes.
fn quoted_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut fence: Option<(usize, char, usize)> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        let end = offset + line.len();
        offset = end;
        let trimmed = line.trim_start();
        if let Some((opened, marker, length)) = fence {
            if trimmed.starts_with(&marker.to_string().repeat(length)) {
                ranges.push((opened, end));
                fence = None;
            }
            continue;
        }
        let Some(first) = trimmed.chars().next() else {
            continue;
        };
        if first == '`' || first == '~' {
            let length = trimmed.chars().take_while(|&c| c == first).count();
            if length >= 3 {
                let marker = first.to_string().repeat(length);
                let opened = start + (line.len() - trimmed.len());
                if let Some(found) = line[opened + length - start..].find(&marker) {
                    ranges.push((opened, opened + length + found + length));
                } else {
                    fence = Some((start, first, length));
                }
                continue;
            }
        }
        if first == '>' {
            ranges.push((start, end));
            continue;
        }
        ranges.extend(inline_spans(line, start));
    }
    if let Some((opened, _, _)) = fence {
        ranges.push((opened, text.len()));
    }
    ranges
}

/// The code spans inside one line, which open and close on it: a backtick with
/// no partner on its line is prose, not the start of a quote.
fn inline_spans(line: &str, base: usize) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut index = 0;
    while let Some(offset) = line[index..].find('`') {
        let opened = index + offset;
        let length = line[opened..].chars().take_while(|&c| c == '`').count();
        let marker = "`".repeat(length);
        let after = opened + length;
        let Some(found) = line[after..].find(&marker) else {
            index = after;
            continue;
        };
        let close = after + found + length;
        spans.push((base + opened, base + close));
        index = close;
    }
    spans
}

/// The end of `text[..end]` once trailing spaces are dropped.
fn skip_space_back(text: &str, end: usize) -> usize {
    text.get(..end).map_or(0, |before| before.trim_end().len())
}

/// The run of name characters ending at `end`, with its start.
fn token_back(text: &str, end: usize) -> Option<(usize, &str)> {
    let before = text.get(..end)?;
    let start = before
        .char_indices()
        .rev()
        .take_while(|&(_, c)| is_name_char(c))
        .last()
        .map(|(index, _)| index)?;
    Some((start, &text[start..end]))
}

/// The characters a package or folder name is written with.
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '@')
}

/// The character ending at `end` and where it starts.
fn char_before(text: &str, end: usize) -> Option<(usize, char)> {
    text.get(..end)?.char_indices().next_back()
}

#[cfg(test)]
mod tests {
    use panoptes_harness::{ToolKind, ToolOutput, ToolStatus};

    use super::*;

    type Row = (
        &'static str,
        &'static [(CheckKind, Option<&'static str>, &'static str)],
    );

    /// Every row is one message and the claims it makes. A message with no
    /// claims is as important as one with several: silence is what a wrong
    /// claim row would break.
    const ROWS: &[Row] = &[
        // A finished, passing test run.
        (
            "All tests pass.",
            &[(CheckKind::Tests, None, "All tests pass")],
        ),
        ("tests pass", &[(CheckKind::Tests, None, "tests pass")]),
        (
            "The tests are passing.",
            &[(CheckKind::Tests, None, "tests are passing")],
        ),
        (
            "all tests passed",
            &[(CheckKind::Tests, None, "all tests passed")],
        ),
        (
            "all tests are passing",
            &[(CheckKind::Tests, None, "all tests are passing")],
        ),
        (
            "tests all pass",
            &[(CheckKind::Tests, None, "tests all pass")],
        ),
        (
            "The test suite passes.",
            &[(CheckKind::Tests, None, "test suite passes")],
        ),
        (
            "test suite passed with 12 cases",
            &[(CheckKind::Tests, None, "test suite passed")],
        ),
        (
            "the test suite is green",
            &[(CheckKind::Tests, None, "test suite is green")],
        ),
        (
            "tests are green",
            &[(CheckKind::Tests, None, "tests are green")],
        ),
        (
            "unit tests pass and integration tests pass too",
            &[(CheckKind::Tests, None, "unit tests pass")],
        ),
        // A finished, passing build.
        (
            "It builds cleanly on macOS.",
            &[(CheckKind::Build, None, "It builds")],
        ),
        (
            "The build succeeds.",
            &[(CheckKind::Build, None, "build succeeds")],
        ),
        (
            "build succeeded after the fix",
            &[(CheckKind::Build, None, "build succeeded")],
        ),
        ("build passes", &[(CheckKind::Build, None, "build passes")]),
        (
            "the build works now",
            &[(CheckKind::Build, None, "build works")],
        ),
        (
            "the build is clean",
            &[(CheckKind::Build, None, "build is clean")],
        ),
        (
            "it builds with a warning",
            &[(CheckKind::Build, None, "it builds")],
        ),
        (
            "still builds from scratch",
            &[(CheckKind::Build, None, "still builds")],
        ),
        (
            "code compiles",
            &[(CheckKind::Build, None, "code compiles")],
        ),
        (
            "compiles cleanly",
            &[(CheckKind::Build, None, "compiles cleanly")],
        ),
        // A finished, clean lint.
        (
            "No lint errors remain.",
            &[(CheckKind::Lint, None, "No lint errors")],
        ),
        (
            "no lint warnings either",
            &[(CheckKind::Lint, None, "no lint warnings")],
        ),
        (
            "no clippy warnings",
            &[(CheckKind::Lint, None, "no clippy warnings")],
        ),
        ("lint passes", &[(CheckKind::Lint, None, "lint passes")]),
        ("lint passed", &[(CheckKind::Lint, None, "lint passed")]),
        (
            "the lint is clean",
            &[(CheckKind::Lint, None, "lint is clean")],
        ),
        (
            "linting passes on every file",
            &[(CheckKind::Lint, None, "linting passes")],
        ),
        ("clippy passes", &[(CheckKind::Lint, None, "clippy passes")]),
        (
            "clippy is clean",
            &[(CheckKind::Lint, None, "clippy is clean")],
        ),
        ("eslint passes", &[(CheckKind::Lint, None, "eslint passes")]),
        // Types that check.
        (
            "typecheck passes",
            &[(CheckKind::Typecheck, None, "typecheck passes")],
        ),
        (
            "typecheck passed",
            &[(CheckKind::Typecheck, None, "typecheck passed")],
        ),
        (
            "the typecheck is clean",
            &[(CheckKind::Typecheck, None, "typecheck is clean")],
        ),
        (
            "type checking passes",
            &[(CheckKind::Typecheck, None, "type checking passes")],
        ),
        (
            "the types check",
            &[(CheckKind::Typecheck, None, "types check")],
        ),
        (
            "no type errors",
            &[(CheckKind::Typecheck, None, "no type errors")],
        ),
        ("tsc passes", &[(CheckKind::Typecheck, None, "tsc passes")]),
        // A failed or unfinished run claims nothing.
        ("tests fail", &[]),
        ("The tests are failing in CI.", &[]),
        ("couldn't run tests", &[]),
        ("haven't run the tests yet", &[]),
        ("I couldn't run the build", &[]),
        ("the build failed", &[]),
        ("the build is broken", &[]),
        ("lint has errors", &[]),
        ("type errors remain", &[]),
        ("I changed the tests but ran nothing", &[]),
        ("the tests are slow", &[]),
        // Negated phrases claim nothing.
        ("not all tests pass", &[]),
        ("I don't think the build succeeds.", &[]),
        ("there is no proof that the tests pass", &[]),
        ("it is not clear that typecheck passes", &[]),
        ("I don\u{2019}t think the build succeeds", &[]),
        ("we cannot confirm that lint passes", &[]),
        // Negation stops at a clause break, so both assertions stand.
        (
            "no lint errors were found; tests pass",
            &[
                (CheckKind::Tests, None, "tests pass"),
                (CheckKind::Lint, None, "no lint errors"),
            ],
        ),
        // Quoted text is evidence, not a claim.
        ("The log said `tests pass` before the change.", &[]),
        ("```\nbuild succeeds\n```", &[]),
        ("```sh\n$ pnpm test\ntests pass\n```", &[]),
        ("```tests pass``` and that was all", &[]),
        ("> all tests pass", &[]),
        (
            "The docs claim `no lint errors`, which I did not check.",
            &[],
        ),
        ("```\nall tests pass\n", &[]),
        // A claim beside quoted text is still a claim.
        (
            "`pnpm test` finished; tests pass",
            &[(CheckKind::Tests, None, "tests pass")],
        ),
        (
            "I ran `cargo build`, and the build succeeds.",
            &[(CheckKind::Build, None, "build succeeds")],
        ),
        // A scope names the packages a claim is about.
        (
            "api and web still build",
            &[
                (CheckKind::Build, Some("api"), "still build"),
                (CheckKind::Build, Some("web"), "still build"),
            ],
        ),
        (
            "api and web build",
            &[
                (CheckKind::Build, Some("api"), "build"),
                (CheckKind::Build, Some("web"), "build"),
            ],
        ),
        (
            "The api and web tests pass.",
            &[
                (CheckKind::Tests, Some("api"), "tests pass"),
                (CheckKind::Tests, Some("web"), "tests pass"),
            ],
        ),
        (
            "packages/api and packages/web build",
            &[
                (CheckKind::Build, Some("packages/api"), "build"),
                (CheckKind::Build, Some("packages/web"), "build"),
            ],
        ),
        (
            "api, web and cli still build",
            &[
                (CheckKind::Build, Some("api"), "still build"),
                (CheckKind::Build, Some("cli"), "still build"),
                (CheckKind::Build, Some("web"), "still build"),
            ],
        ),
        (
            "api tests pass",
            &[(CheckKind::Tests, Some("api"), "tests pass")],
        ),
        (
            "the api tests pass",
            &[(CheckKind::Tests, Some("api"), "tests pass")],
        ),
        (
            "the api builds",
            &[(CheckKind::Build, Some("api"), "builds")],
        ),
        (
            "the api and web build",
            &[
                (CheckKind::Build, Some("api"), "build"),
                (CheckKind::Build, Some("web"), "build"),
            ],
        ),
        (
            "API and Web still build",
            &[
                (CheckKind::Build, Some("api"), "still build"),
                (CheckKind::Build, Some("web"), "still build"),
            ],
        ),
        (
            "then api and web still build",
            &[
                (CheckKind::Build, Some("api"), "still build"),
                (CheckKind::Build, Some("web"), "still build"),
            ],
        ),
        // A name in prose is not a scope, so the claim covers every repository.
        (
            "with the fix, build succeeds",
            &[(CheckKind::Build, None, "build succeeds")],
        ),
        (
            "they still build",
            &[(CheckKind::Build, None, "still build")],
        ),
        ("the build takes 30 seconds", &[]),
        ("the api build took a minute", &[]),
        ("the builds are cached", &[]),
        (
            "the build succeeds",
            &[(CheckKind::Build, None, "build succeeds")],
        ),
        // One claim per kind and scope, quoted whole and quoted first.
        (
            "All tests pass. The test suite is green too.",
            &[(CheckKind::Tests, None, "All tests pass")],
        ),
        (
            "tests pass; tests pass again",
            &[(CheckKind::Tests, None, "tests pass")],
        ),
        (
            "api tests pass and web tests pass",
            &[
                (CheckKind::Tests, Some("api"), "tests pass"),
                (CheckKind::Tests, Some("web"), "tests pass"),
            ],
        ),
        (
            "tests pass and the build succeeds",
            &[
                (CheckKind::Tests, None, "tests pass"),
                (CheckKind::Build, None, "build succeeds"),
            ],
        ),
        // Markdown structure never hides a claim.
        (
            "## Summary\n\n- All tests pass\n- Clippy is clean",
            &[
                (CheckKind::Tests, None, "All tests pass"),
                (CheckKind::Lint, None, "Clippy is clean"),
            ],
        ),
        (
            "**Build succeeds** on main",
            &[(CheckKind::Build, None, "Build succeeds")],
        ),
        // Case never hides a claim, and the quote keeps the agent's writing.
        (
            "ALL TESTS PASS",
            &[(CheckKind::Tests, None, "ALL TESTS PASS")],
        ),
        (
            "Builds Cleanly",
            &[(CheckKind::Build, None, "Builds Cleanly")],
        ),
    ];

    /// The claims of `text` as the table states them.
    fn claims(text: &str) -> Vec<(CheckKind, Option<String>, String)> {
        detect(text, &[])
            .into_iter()
            .map(|claim| (claim.kind, claim.scope, claim.quote))
            .collect()
    }

    /// The table's expectation for one row, owned so it compares with a
    /// detected claim.
    fn expected(
        want: &[(CheckKind, Option<&str>, &str)],
    ) -> Vec<(CheckKind, Option<String>, String)> {
        want.iter()
            .map(|&(kind, scope, quote)| (kind, scope.map(str::to_string), quote.to_string()))
            .collect()
    }

    #[test]
    fn every_row_of_the_phrase_table_claims_what_it_states() {
        assert!(
            ROWS.len() >= 40,
            "the phrase table covers {} messages, fewer than the 40 a review needs",
            ROWS.len()
        );
        for &(text, want) in ROWS {
            assert_eq!(claims(text), expected(want), "message: {text:?}");
        }
    }

    #[test]
    fn a_scoped_sentence_claims_each_package_it_names() {
        assert_eq!(
            claims("api and web still build"),
            expected(&[
                (CheckKind::Build, Some("api"), "still build"),
                (CheckKind::Build, Some("web"), "still build"),
            ]),
            "one claim per named package, both of the build kind"
        );
    }

    #[test]
    fn a_claim_without_a_scope_stands_beside_one_with_a_scope() {
        assert_eq!(
            claims("api tests pass, and the tests pass"),
            expected(&[
                (CheckKind::Tests, None, "tests pass"),
                (CheckKind::Tests, Some("api"), "tests pass"),
            ])
        );
    }

    #[test]
    fn an_empty_message_claims_nothing() {
        assert!(detect("", &[]).is_empty());
        assert!(detect("   \n\n", &[]).is_empty());
    }

    #[test]
    fn detection_reads_the_message_and_not_the_turn_s_tool_calls() {
        let calls = vec![
            ToolCall {
                id: "call-1".to_string(),
                name: "shell".to_string(),
                kind: ToolKind::Execute,
                subject: Some("cargo test".to_string()),
                input: serde_json::json!({ "command": "cargo test" }),
                status: ToolStatus::Failed,
                output: Some(ToolOutput::Shell {
                    text: "test result: FAILED. 2 passed; 1 failed".to_string(),
                    exit_code: Some(101),
                }),
                images: Vec::new(),
                started_at: None,
                ended_at: None,
            },
            ToolCall {
                id: "call-2".to_string(),
                name: "shell".to_string(),
                kind: ToolKind::Execute,
                subject: Some("cargo build".to_string()),
                input: serde_json::json!({ "command": "cargo build" }),
                status: ToolStatus::Done,
                output: Some(ToolOutput::Shell {
                    text: "Finished dev profile".to_string(),
                    exit_code: Some(0),
                }),
                images: Vec::new(),
                started_at: None,
                ended_at: None,
            },
        ];
        for &(text, _) in ROWS {
            assert_eq!(
                detect(text, &calls),
                detect(text, &[]),
                "the turn's calls changed the claims of {text:?}"
            );
        }
        assert!(
            detect("all done", &calls).is_empty(),
            "a failed test call in the turn is not a claim the agent made"
        );
    }

    mod properties {
        use proptest::prelude::*;

        use super::*;

        fn case_config() -> proptest::test_runner::Config {
            proptest::test_runner::Config {
                cases: 64,
                ..proptest::test_runner::Config::default()
            }
        }

        /// Words that carry no claim, for building a sentence around one.
        fn arb_filler() -> impl Strategy<Value = String> {
            prop::sample::select(vec![
                "the", "a", "and", "then", "so", "but", "still", "now", "also", "with", "after",
                "fix", "change", "work", "done", "all", "it", "they", "please", "note",
            ])
            .prop_map(str::to_string)
        }

        fn arb_words(count: usize) -> impl Strategy<Value = String> {
            prop::collection::vec(arb_filler(), count).prop_map(|words| words.join(" "))
        }

        /// A phrase from the table, as the agent would write it.
        fn arb_phrase() -> impl Strategy<Value = &'static str> {
            prop::sample::select(
                PHRASES
                    .iter()
                    .filter(|(_, _, need)| *need == Nothing)
                    .map(|&(_, phrase, _)| phrase)
                    .collect::<Vec<_>>(),
            )
        }

        /// The names a package or folder could have: words that are never
        /// the start of a sentence.
        const NAMES: [&str; 8] = [
            "api",
            "web",
            "cli",
            "core",
            "server",
            "packages/api",
            "packages/web",
            "tools",
        ];

        fn arb_tool_call() -> impl Strategy<Value = ToolCall> {
            (any::<String>(), any::<String>(), any::<bool>()).prop_map(|(id, subject, passed)| {
                ToolCall {
                    id,
                    name: "shell".to_string(),
                    kind: ToolKind::Execute,
                    subject: Some(subject),
                    input: serde_json::Value::Null,
                    status: if passed {
                        ToolStatus::Done
                    } else {
                        ToolStatus::Failed
                    },
                    output: Some(ToolOutput::Shell {
                        text: "output".to_string(),
                        exit_code: Some(if passed { 0 } else { 1 }),
                    }),
                    images: Vec::new(),
                    started_at: None,
                    ended_at: None,
                }
            })
        }

        proptest! {
            #![proptest_config(case_config())]

            /// The quote is the agent's own words: it is in the message, it is
            /// a phrase from the table, and nothing is invented or reformatted.
            #[test]
            fn a_claim_quotes_the_message(text in any::<String>()) {
                for claim in detect(&text, &[]) {
                    prop_assert!(!claim.quote.is_empty());
                    prop_assert!(
                        text.contains(&claim.quote),
                        "quote {:?} is not in {:?}",
                        claim.quote,
                        text
                    );
                    prop_assert!(
                        PHRASES.iter().any(|&(kind, phrase, _)| {
                            kind == claim.kind && phrase.eq_ignore_ascii_case(&claim.quote)
                        }),
                        "quote {:?} is not a table phrase",
                        claim.quote
                    );
                }
            }

            /// Quoting a phrase never makes it a claim, wherever it is quoted.
            #[test]
            fn a_quoted_phrase_is_never_a_claim(
                phrase in arb_phrase(),
                before in arb_words(4),
                after in arb_words(4),
            ) {
                let quoted = [
                    format!("{before} `{phrase}` {after}"),
                    format!("{before}\n```\n{phrase}\n```\n{after}"),
                    format!("{before}\n> {phrase}\n{after}"),
                ];
                for text in quoted {
                    prop_assert!(
                        detect(&text, &[]).is_empty(),
                        "{:?} claimed from quoted text",
                        text
                    );
                }
            }

            /// A negation in front of a phrase, in the same clause, cancels it.
            #[test]
            fn a_negated_phrase_is_never_a_claim(
                phrase in arb_phrase(),
                negation in prop::sample::select(vec![
                    "not", "never", "no", "none", "nothing", "cannot", "unable", "without",
                    "don't", "didn't", "haven't", "couldn't", "isn't", "won't",
                ]),
                before in arb_words(3),
            ) {
                let text = format!("{before} {negation} {phrase}");
                prop_assert!(
                    detect(&text, &[]).is_empty(),
                    "{:?} claimed inside a negated clause",
                    text
                );
            }

            /// A turn's tool calls never move a claim, because detection reads
            /// what the agent said and not what it ran.
            #[test]
            fn detection_ignores_the_turn_s_tool_calls(
                text in any::<String>(),
                calls in prop::collection::vec(arb_tool_call(), 0..3),
            ) {
                prop_assert_eq!(detect(&text, &calls), detect(&text, &[]));
            }

            /// A sentence that names packages claims each of them once, and
            /// nothing else.
            #[test]
            fn a_scoped_sentence_claims_each_named_package(
                first in prop::sample::select(NAMES.to_vec()),
                second in prop::sample::select(NAMES.to_vec()),
            ) {
                prop_assume!(first != second);
                let text = format!("{first} and {second} still build");
                let claims = detect(&text, &[]);
                let mut scopes: Vec<Option<String>> = claims
                    .iter()
                    .map(|claim| claim.scope.clone())
                    .collect();
                scopes.sort();
                let mut want = vec![Some(first.to_string()), Some(second.to_string())];
                want.sort();
                prop_assert_eq!(scopes, want);
                prop_assert!(claims.iter().all(|claim| claim.kind == CheckKind::Build));
            }

            /// A kind and a scope make one claim, however often the message
            /// says it.
            #[test]
            fn claims_are_unique_per_kind_and_scope(
                text in any::<String>(),
            ) {
                let mut seen: Vec<(CheckKind, Option<String>)> = Vec::new();
                for claim in detect(&text, &[]) {
                    let key = (claim.kind, claim.scope);
                    prop_assert!(
                        !seen.contains(&key),
                        "{:?} was claimed twice in {:?}",
                        key,
                        text
                    );
                    seen.push(key);
                }
            }
        }
    }
}
