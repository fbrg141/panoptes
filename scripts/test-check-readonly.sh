#!/bin/sh
# Fixture suite for scripts/check-readonly.sh: a clean tree passes, a write or
# a process outside the store fails, and the store and test code are exempt.
# Run by scripts/check.sh. POSIX sh only.
set -eu
checker="$(cd "$(dirname "$0")" && pwd)/check-readonly.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/check-readonly-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT INT TERM

tree() {
    rm -rf "$work/repo"
    mkdir -p "$work/repo/crates/panoptes-core/src" "$work/repo/crates/panoptes-app/src"
    printf 'pub fn read() {}\n' > "$work/repo/crates/panoptes-app/src/lib.rs"
}

expect() {
    want=$1 name=$2
    if sh "$checker" "$work/repo" 2>/dev/null; then got=pass; else got=fail; fi
    if [ "$got" != "$want" ]; then
        echo "check-readonly test failed: $name (wanted $want, got $got)" >&2
        exit 1
    fi
}

tree
expect pass "clean tree"

tree
printf 'fn f() { std::fs::write("x", "y").unwrap(); }\n' >> "$work/repo/crates/panoptes-app/src/lib.rs"
expect fail "a file write"

tree
printf 'use std::process::{Command, Stdio};\n' >> "$work/repo/crates/panoptes-app/src/lib.rs"
expect fail "a process"

tree
printf 'fn save() { std::fs::rename("a", "b").unwrap(); }\n' > "$work/repo/crates/panoptes-core/src/store.rs"
expect pass "the store writes"

tree
printf '#[cfg(test)]\nmod tests { fn t() { std::fs::write("x", "y").unwrap(); } }\n' >> "$work/repo/crates/panoptes-app/src/lib.rs"
expect pass "test code writes"
