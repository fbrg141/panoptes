#!/bin/sh
# Every check a change must pass: Rust formatting, clippy (warnings are
# errors), every test, the commit-message linter, the escape-route check and
# the read-only check. The pre-push hook and CI run it too.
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
