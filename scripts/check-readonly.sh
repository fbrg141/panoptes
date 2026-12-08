#!/bin/sh
# Read-only check. Panoptes reads; it never starts a process or writes a
# file, except the project store. Fails when Rust source outside
# crates/panoptes-core/src/store.rs and the shared test fixtures
# (crates/panoptes-harness/src/fixtures.rs) names a process or a
# file-writing call. Test code is exempt: a file is read only up to its
# first `#[cfg(test)]` line, and `tests/` folders and `*_tests.rs` files
# are skipped.
#
# Usage: sh scripts/check-readonly.sh [ <root> ]   (default: the repository)
# POSIX sh only.
set -eu
root=${1:-"$(cd "$(dirname "$0")/.." && pwd)"}
cd "$root"

pattern='process::(\{[^}]*)?Command|Command::new|tokio::process|fs::write|File::create|OpenOptions|File::options|create_dir|remove_file|remove_dir|fs::rename|fs::copy|set_permissions|set_modified|hard_link|symlink|set_len'

found=0
for file in $(find crates -path '*/src/*' -name '*.rs' ! -name '*_tests.rs' ! -path '*/tests/*' | sort); do
    case "$file" in
        crates/panoptes-core/src/store.rs | crates/panoptes-harness/src/fixtures.rs) continue ;;
    esac
    hits=$(awk '/^[[:space:]]*#\[cfg\(test\)\]/ { exit } { printf "%d:%s\n", NR, $0 }' "$file" |
        grep -E "$pattern" || true)
    if [ -n "$hits" ]; then
        printf '%s\n' "$hits" | sed "s|^|$file:|" >&2
        found=1
    fi
done

if [ "$found" -ne 0 ]; then
    echo "check-readonly: Panoptes only reads. Move the write into the project store or a test." >&2
    exit 1
fi
