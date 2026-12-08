#!/bin/sh
# Every check a change must pass: Rust formatting, clippy (warnings are
# errors), every test, the commit-message linter and the escape-route check.
# The pre-push hook runs it too.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
sh scripts/test-commit-msg.sh
sh scripts/check-escapes.sh
sh scripts/test-check-escapes.sh
sh scripts/check-readonly.sh
sh scripts/test-check-readonly.sh
