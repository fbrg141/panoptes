#!/bin/sh
# Fixture suite for scripts/check-escapes.sh. Covers every required pattern
# failing, valid lines passing (doc comments, marker words outside comments,
# pre-existing matches, clean code), the allowlist, and the base selection:
# origin/main when present, HEAD~1 when not, committed and working-tree
# changes both checked. Run by scripts/check.sh. POSIX sh only.
set -eu

script_dir="$(cd "$(dirname "$0")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"
checker="$repo_root/scripts/check-escapes.sh"
allow_template="$repo_root/scripts/escapes-allow.txt"

work="$(mktemp -d "${TMPDIR:-/tmp}/check-escapes-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT INT TERM

failures=0
repos=0

# git rebase -x and git hooks export GIT_DIR, GIT_INDEX_FILE and the other
# git location variables into every child process. A fixture git command
# that picks them up acts on the caller's repository instead of the
# fixture's own, silently: commits land on the caller's HEAD, fixture
# update-ref calls rewrite its refs, and fixture files enter its index —
# all while the suite reports ok, which is how it wrecked a linked
# worktree during the review's mandated rebase -x. Every git command this
# suite runs therefore drops the location variables first, and the checker
# under test is started through the same strip, so its own git commands
# stay inside the fixture repository no matter how the suite was started.
clean_git_env() {
    env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE \
        -u GIT_OBJECT_DIRECTORY -u GIT_ALTERNATE_OBJECT_DIRECTORIES \
        -u GIT_COMMON_DIR -u GIT_NAMESPACE "$@"
}
git() { clean_git_env git "$@"; }

ok() { printf 'ok   - %s\n' "$1"; }
fail() {
    printf 'FAIL - %s\n' "$1"
    failures=$((failures + 1))
}

# expect_violation <desc> <diff-file> <fragment>... : the check must fail and
# the report must contain each fragment.
expect_violation() {
    desc="$1"
    file="$2"
    shift 2
    out="$work/output.txt"
    if clean_git_env sh "$checker" --diff "$file" > "$out" 2>&1; then
        fail "$desc: check passed, expected a violation"
        return
    fi
    while [ $# -gt 0 ]; do
        if ! grep -qF -- "$1" "$out"; then
            fail "$desc: report is missing '$1'"
            cat "$out"
            return
        fi
        shift
    done
    ok "$desc"
}

# expect_clean <desc> <diff-file> : the check must pass.
expect_clean() {
    desc="$1"
    file="$2"
    out="$work/output.txt"
    if clean_git_env sh "$checker" --diff "$file" > "$out" 2>&1; then
        ok "$desc"
    else
        fail "$desc: check failed"
        cat "$out"
    fi
}

report_fragment() { # file line rule
    printf '%s:%s: %s: ' "$1" "$2" "$3"
}

# one_line <desc> <line-number> <rule> <added-line...>: the added line sits
# in a minimal one-file diff below one context line.
one_line() {
    desc=$1
    lineno=$2
    rule=$3
    shift 3
    diff_file="$work/diff.txt"
    lines="$work/lines.txt"
    printf '%s\n' "$@" > "$lines"
    printf 'diff --git a/src/thing.rs b/src/thing.rs\nindex 1111111..2222222 100644\n--- a/src/thing.rs\n+++ b/src/thing.rs\n@@ -10,2 +10,2 @@\n fn untouched() {}\n' > "$diff_file"
    sed 's/^/+/' "$lines" >> "$diff_file"
    want="$(report_fragment src/thing.rs "$lineno" "$rule")"
    expect_violation "$desc" "$diff_file" "$want"
}

# --- Every required pattern fails -------------------------------------------

# Several hunks in one file: the new-line numbers come from the hunk headers
# (hunk one starts at 3, hunk two at 24).
printf 'diff --git a/src/thing.rs b/src/thing.rs\nindex 1111111..2222222 100644\n--- a/src/thing.rs\n+++ b/src/thing.rs\n@@ -3,3 +3,4 @@\n // TODO: pre-existing, not part of this change\n-// TODO: replaced by the new path\n+// TODO: new reason\n+let ok_now = true;\n@@ -20,2 +24,3 @@\n+// FIXME: revisit the timeout\n+// let stale = build_stale();\n' > "$work/multi-hunk.diff"
expect_violation "todo marker in an added comment is flagged" "$work/multi-hunk.diff" \
    "$(report_fragment src/thing.rs 4 marker-in-comment)// TODO: new reason" \
    "$(report_fragment src/thing.rs 24 marker-in-comment)// FIXME: revisit the timeout" \
    "$(report_fragment src/thing.rs 25 commented-out-code)// let stale"
hunk2="$(clean_git_env sh "$checker" --diff "$work/multi-hunk.diff" 2>&1 || true)"
if printf '%s\n' "$hunk2" | grep -q "not part of this change" ||
    printf '%s\n' "$hunk2" | grep -q "replaced by the new path"; then
    fail "markers in context and removed lines are reported"
else
    ok "markers in context and removed lines pass"
fi

one_line "fixme marker in an added comment is flagged" 11 marker-in-comment '// FIXME: the lock is held too long'
one_line "hack marker in an added block comment is flagged" 11 marker-in-comment '/* HACK: bypass the parser for speed */'
one_line "xxx marker in an added block-comment continuation is flagged" 11 marker-in-comment ' * XXX: redo this whole branch'
one_line "workaround marker in an added shell comment is flagged" 11 marker-in-comment '# workaround: retry until the port is free'
one_line "sql dash-dash comment with a workaround marker is flagged" 11 marker-in-comment '-- workaround for the missing index'
one_line "html comment with a TODO marker is flagged" 11 marker-in-comment '<!-- TODO: remove once the beta ends -->'
one_line "commented-out let binding is flagged" 11 commented-out-code '    // let count = compute_total();'
one_line "commented-out let with mut is flagged" 11 commented-out-code '// let mut buffer = Vec::new();'
one_line "commented-out fn is flagged" 11 commented-out-code '// fn old_api(x: u32) -> u32 {'
one_line "commented-out closing brace is flagged" 11 commented-out-code '    //}'
one_line "commented-out else block is flagged" 11 commented-out-code '// } else {'
one_line "commented-out use statement is flagged" 11 commented-out-code '// use crate::store::turns;'
one_line "commented-out impl is flagged" 11 commented-out-code '// impl Display for Wrap {'
one_line "commented-out return is flagged" 11 commented-out-code '// return Err(Lost);'
one_line "allow attribute is flagged" 11 allow-attr '#[allow(clippy::too_many_lines)]'
one_line "inner allow attribute is flagged" 11 allow-attr '#![allow(dead_code)]'
one_line "ignore attribute is flagged" 11 ignore-attr '#[ignore = "flaky on CI runners"]'
one_line "eslint-disable is flagged" 11 eslint-disable '// eslint-disable-next-line @typescript-eslint/no-explicit-any'
one_line "ts-ignore is flagged" 11 ts-ignore '// @ts-ignore the mock has no types'
one_line "it.skip is flagged" 11 skipped-test 'it.skip("loads the registry", () => {});'
one_line "test.skip is flagged" 11 skipped-test 'test.skip("round trip", () => {});'
one_line "describe.skip (bare .skip) is flagged" 11 skipped-test 'describe.skip("suite", () => {});'

# --- Valid added lines pass --------------------------------------------------

printf 'diff --git a/src/ok.rs b/src/ok.rs\nindex 1111111..2222222 100644\n--- a/src/ok.rs\n+++ b/src/ok.rs\n@@ -1,2 +1,9 @@\n+/// Builds the summary; lets the caller pick the width.\n+/// let the caller decide the scope of the diff.\n+//! Internal detail: see the module docs.\n+let label = "show todos";\n+let todo_count = items.len();\n+let note = "TODO: pending review";\n+// Reset the counters after every round.\n' > "$work/docs-pass.diff"
expect_clean "doc comments and marker words outside comments pass" "$work/docs-pass.diff"

printf 'diff --git a/src/clean.rs b/src/clean.rs\nindex 1111111..2222222 100644\n--- a/src/clean.rs\n+++ b/src/clean.rs\n@@ -1,1 +1,4 @@\n+let area = width * height;\n+let hex = "#F1EDE4";\n+fn total(counts: &[u64]) -> u64 { counts.iter().sum() }\n' > "$work/code-pass.diff"
expect_clean "clean code lines pass" "$work/code-pass.diff"

printf 'diff --git a/scripts/readme.md b/scripts/readme.md\nindex 1111111..2222222 100644\n--- a/scripts/readme.md\n+++ b/scripts/readme.md\n@@ -1,1 +1,2 @@\n+Prose quoting a marker in a string stays fine, like "TODO".\n' > "$work/prose.diff"
expect_clean "prose quoting a marker in a string passes" "$work/prose.diff"

# --- Usage guard -------------------------------------------------------------

if clean_git_env sh "$checker" --diff > "$work/out.txt" 2>&1; then
    fail "missing diff argument is refused"
else
    ok "missing diff argument is refused"
fi

# --- Base selection through the real flow over temp repositories -------------

new_repo() {
    repos=$((repos + 1))
    repo="$work/repo$repos"
    mkdir -p "$repo/scripts"
    cp "$checker" "$repo/scripts/check-escapes.sh"
    cp "$allow_template" "$repo/scripts/escapes-allow.txt"
    cd "$repo" &&
        git init -q >/dev/null &&
        git config user.email tester@example.com &&
        git config user.name "Escape Test" &&
        cd "$repo_root"
}

run_checker() {
    out="$work/output.txt"
    (cd "$repo" && clean_git_env sh scripts/check-escapes.sh) > "$out" 2>&1
}

expect_repo_violation() { # desc, fragment...
    desc="$1"
    shift
    if run_checker; then
        fail "$desc: checker passed, expected a violation"
        return
    fi
    while [ $# -gt 0 ]; do
        if ! grep -qF -- "$1" "$out"; then
            fail "$desc: report is missing '$1'"
            cat "$out"
            return
        fi
        shift
    done
    ok "$desc"
}

expect_repo_clean() {
    if run_checker; then
        ok "$1"
    else
        fail "$1: checker failed"
        cat "$out"
    fi
}

# Committed changes since origin/main are flagged, deduplicated across the
# working-tree and committed diffs.
new_repo &&
    (cd "$repo" && git commit --allow-empty -qm base &&
        git update-ref refs/remotes/origin/main HEAD)
printf '// TODO: the retry loop never stops\n' > "$repo/escape.rs"
(cd "$repo" && git add -A && git commit -qm "add marker")
expect_repo_violation "committed change since origin/main is flagged" \
    "escape.rs:1: marker-in-comment: // TODO: the retry loop never stops"
reports="$(grep -cF 'escape.rs:1: marker-in-comment' "$work/output.txt" || true)"
if [ "$reports" -eq 1 ]; then
    ok "identical reports from both diffs are deduplicated"
else
    fail "expected one report for the committed violation, got $reports"
fi

# Uncommitted working-tree changes are flagged.
new_repo
printf 'hello\n' > "$repo/note.txt"
(cd "$repo" && git add -A && git commit -qm base &&
    git update-ref refs/remotes/origin/main HEAD)
printf '// FIXME: soon\n' >> "$repo/note.txt"
expect_repo_violation "uncommitted working-tree change is flagged" \
    "note.txt:2: marker-in-comment: // FIXME: soon"

# With no origin/main, the last commit is checked through HEAD~1.
new_repo
printf 'clean line\n' > "$repo/first.txt"
(cd "$repo" && git add -A && git commit -qm first)
printf '// TODO: stop\n' >> "$repo/first.txt"
(cd "$repo" && git add -A && git commit -qm second)
expect_repo_violation "no origin/main falls back to HEAD~1" \
    "first.txt:2: marker-in-comment: // TODO: stop"

# A clean change set passes both paths.
new_repo &&
    (cd "$repo" && git commit --allow-empty -qm base &&
        git update-ref refs/remotes/origin/main HEAD)
printf 'fn clean() {}\n' > "$repo/code.rs"
(cd "$repo" && git add -A && git commit -qm clean)
expect_repo_clean "clean branch passes"

# --- Allowlist ---------------------------------------------------------------

# Allowlist entries exempt matching violations only: right file and pattern.
new_repo &&
    (cd "$repo" && git commit --allow-empty -qm base &&
        git update-ref refs/remotes/origin/main HEAD)
printf '// TODO: keep this, reasons live in the docs\n' > "$repo/escape.rs"
mkdir -p "$repo/docs"
printf '// FIXME: allowed here\n// TODO: not this one\n' > "$repo/docs/note.md"
(cd "$repo" && git add -A && git commit -qm "add markers")
expect_repo_violation "before any allowlist entry the violations are flagged" \
    "escape.rs:1: marker-in-comment" \
    "docs/note.md:1: marker-in-comment" \
    "docs/note.md:2: marker-in-comment"
cat > "$repo/scripts/escapes-allow.txt" <<'EOF'
escape.rs: // TODO  # reviewed and documented by the orchestrator
docs/: FIXME: allowed here  # fixture prose
docs/: TODO: not this one  # fixture prose
EOF
expect_repo_clean "allowlist entries exempt matching violations"
# The wrong file and the wrong pattern stay flagged.
cat > "$repo/scripts/escapes-allow.txt" <<'EOF'
other.rs: // TODO  # wrong file
docs/: FIXME: not this one  # wrong pattern
docs/: TODO: absent marker  # wrong pattern
EOF
if run_checker; then
    fail "non-matching allowlist entries do not exempt"
else
    ok "non-matching allowlist entries do not exempt"
fi
grep -qF "docs/note.md:1: marker-in-comment: // FIXME: allowed here" "$out" ||
    fail "non-matching allowlist entries do not exempt: FIXME line lost"
grep -qF "escape.rs:1: marker-in-comment" "$out" ||
    fail "non-matching allowlist entries do not exempt: escape.rs lost"

# A zero-byte allowlist must not swallow the first violation: with no
# records to read, the two-file idiom used to treat the first violation as
# the first allowlist entry, its text even parsed as a plausible one, and
# the check passed silently. A checker that catches escapes never has a
# silent-pass mode.
new_repo &&
    (cd "$repo" && git commit --allow-empty -qm base &&
        git update-ref refs/remotes/origin/main HEAD)
printf '// TODO: probe\n' > "$repo/escape.rs"
(cd "$repo" && git add -A && git commit -qm "add marker")
: > "$repo/scripts/escapes-allow.txt"
expect_repo_violation "zero-byte allowlist does not swallow the first violation" \
    "escape.rs:1: marker-in-comment: // TODO: probe"

# Prefix entries with a trailing * match by prefix, with or without a slash.
printf 'diff --git a/src/deep/x.rs b/src/deep/x.rs\nindex 1111111..2222222 100644\n--- /dev/null\n+++ b/src/deep/x.rs\n@@ -0,0 +1 @@\n+#[allow(dead_code)]\n' > "$repo/sub.diff"
cat > "$repo/scripts/escapes-allow.txt" <<'EOF'
src/deep*: #[allow  # wildcard prefix, reviewed by the orchestrator
EOF
cd_repo_run() {
    out="$work/output.txt"
    (cd "$repo" && clean_git_env sh scripts/check-escapes.sh --diff sub.diff) > "$out" 2>&1
}
if cd_repo_run; then
    ok "wildcard prefix entries exempt matching violations"
else
    fail "wildcard prefix entries exempt matching violations"
    cat "$out"
fi
cat > "$repo/scripts/escapes-allow.txt" <<'EOF'
elsewhere/*: #[allow  # wrong prefix
EOF
if cd_repo_run; then
    fail "wrong wildcard prefix stays flagged"
else
    if grep -qF "src/deep/x.rs:1: allow-attr: #[allow(dead_code)]" "$out"; then
        ok "wrong wildcard prefix stays flagged"
    else
        fail "wrong wildcard prefix stays flagged: line lost"
        cat "$out"
    fi
fi

# --- Fixtures stay isolated from the caller's git environment -------------

# git rebase -x and git hooks export GIT_DIR, GIT_INDEX_FILE and the other
# git location variables into every child process. A fixture git command
# that picks them up acts on the caller's repository instead of the
# fixture's, silently: commits land on the caller's HEAD, fixture
# update-ref calls rewrite its refs, and fixture files enter its index and
# worktree, which is exactly how this suite wrecked a linked worktree
# during the review's mandated rebase -x. Fill the environment the way
# rebase does, with every location variable pointing at a stand-in for the
# caller's repository, run one full fixture flow, and require the stand-in
# to emerge untouched while the flow still flags the fixture's own
# violation. The stand-in holds no origin/main, so a rewritten
# refs/remotes/origin/main is proof of damage.
victim="$work/victim"
mkdir -p "$victim"
git init -q "$victim"
(cd "$victim" && git config user.email tester@example.com &&
    git config user.name "Escape Test" &&
    git commit --allow-empty -qm "victim base")
victim_head="$(git --git-dir="$victim/.git" rev-parse HEAD)"
export GIT_DIR="$victim/.git" \
    GIT_INDEX_FILE="$victim/.git/index" \
    GIT_OBJECT_DIRECTORY="$victim/.git/objects" \
    GIT_ALTERNATE_OBJECT_DIRECTORIES="$victim/.git/objects" \
    GIT_COMMON_DIR="$victim/.git"
new_repo &&
    (cd "$repo" && git commit --allow-empty -qm base &&
        git update-ref refs/remotes/origin/main HEAD)
printf '// TODO: the retry loop never stops\n' > "$repo/escape.rs"
(cd "$repo" && git add -A && git commit -qm "add marker")
expect_repo_violation "fixture git commands still flag the fixture's own violation" \
    "escape.rs:1: marker-in-comment: // TODO: the retry loop never stops"
unset GIT_DIR GIT_INDEX_FILE GIT_OBJECT_DIRECTORY \
    GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_COMMON_DIR
if [ "$(git --git-dir="$victim/.git" rev-parse HEAD)" = "$victim_head" ]; then
    ok "inherited git environment never moved the caller's HEAD"
else
    fail "inherited git environment moved the caller's HEAD"
fi
if git --git-dir="$victim/.git" rev-parse -q --verify refs/remotes/origin/main >/dev/null 2>&1; then
    fail "inherited git environment rewrote the caller's origin/main"
else
    ok "inherited git environment never rewrote the caller's origin/main"
fi
victim_status="$(git --git-dir="$victim/.git" --work-tree="$victim" status --porcelain)"
if [ -z "$victim_status" ]; then
    ok "inherited git environment left the caller's worktree clean"
else
    fail "inherited git environment left files in the caller's worktree"
fi

if [ "$failures" -eq 0 ]; then
    printf 'all check-escapes fixtures passed\n'
else
    printf '%d check-escapes fixture(s) failed\n' "$failures" >&2
    exit 1
fi
