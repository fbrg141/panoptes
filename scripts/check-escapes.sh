#!/bin/sh
# Escape-route check. Fails when an added line adds a TODO, FIXME, HACK, XXX
# or workaround marker inside a comment, commented-out Rust code, a lint
# suppression or a skipped test. Added lines come from two diffs:
# the working tree, so uncommitted work is checked before it is committed,
# and the commits, so an escape committed and later replaced is still caught.
# Both diff against origin/main; on main (HEAD at origin/main) the working
# tree diffs against HEAD and the commits against HEAD~1. Untracked files
# are not read; they join the working-tree diff once git tracks them.
#
# The checker and its fixture suite quote the patterns they look for, so
# they cannot flag themselves and are exempt from their own scan.
#
# Exceptions live in scripts/escapes-allow.txt, read relative to the
# repository root, one `path:pattern  # reason` per line. `path` matches a
# file exactly, or every file under it when it ends with a slash, or as a
# prefix when it ends with a `*`. `pattern` is the text to find on the added
# line. Only the orchestrator adds entries, each with its reason.
#
# POSIX sh only, like check-commit-msg.sh.
set -eu
cd "$(dirname "$0")/.."

allow_file="scripts/escapes-allow.txt"

usage() {
    cat >&2 <<'EOF'
Usage: sh scripts/check-escapes.sh [ --diff <file> ]

Without arguments, checks the working tree and the commits against
origin/main (HEAD~1 on main). With --diff, checks one file holding git
diff -U0 output instead; used by scripts/test-check-escapes.sh. Both modes
apply scripts/escapes-allow.txt the same way.
EOF
    exit 2
}

# Reads a git diff (-U0) on stdin and prints raw violations as
# file<TAB>line<TAB>rule<TAB>line-text.
detect() {
    awk '
        BEGIN {
            skip["scripts/check-escapes.sh"] = 1
            skip["scripts/test-check-escapes.sh"] = 1
            skip["scripts/escapes-allow.txt"] = 1
        }

        function flag(rule) {
            printf "%s\t%d\t%s\t%s\n", path, nl, rule, content
        }

        /^diff --git / { path = ""; next }

        /^\+\+\+ / {
            p = substr($0, 7)
            path = (p == "/dev/null") ? "" : p
            next
        }

        /^@@/ {
            if (match($0, /\+[0-9]+/)) {
                nl = substr($0, RSTART + 1, RLENGTH - 1) + 0
            }
            next
        }

        # Context lines count towards the new file; removed lines do not.
        /^ / { nl++; next }
        /^-/ { next }

        /^\+/ {
            if (path == "" || path in skip) { nl++; next }
            content = substr($0, 2)

            # Marker words in a comment: a line comment, a block comment,
            # its continuation line, a shell or Python or TOML comment, a
            # SQL or Lua comment, or an HTML comment.
            if (content ~ /(^|[^A-Za-z0-9_])(TODO|FIXME|HACK|XXX|workaround)([^A-Za-z0-9_]|$)/ &&
                (content ~ /\/\// || content ~ /\/\*|\*\// ||
                 content ~ /(^|[^A-Za-z0-9_])(#|--)/ || content ~ /<!--/ ||
                 content ~ /^[ \t]*\*([ \t]|$)/)) {
                flag("marker-in-comment")
            }

            # Commented-out Rust: a `//` line comment (not `///` or `//!`)
            # whose text starts like the start or end of a statement.
            if (content ~ /^[ \t]*\/\/([^\/!]|$)/) {
                code = content
                sub(/^[ \t]*\/\//, "", code)
                sub(/^[ \t]+/, "", code)
                if (code ~ /^\}/ ||
                    code ~ /^let[ ]+[A-Za-z_][A-Za-z0-9_]*[ ]*=/ ||
                    code ~ /^let[ ]+mut[ ]+[A-Za-z_][A-Za-z0-9_]*[ ]*=/ ||
                    code ~ /^fn[ ]+[A-Za-z_][A-Za-z0-9_]*[ ]*\(/ ||
                    code ~ /^use[ ]+[A-Za-z_][A-Za-z0-9_]*::/ ||
                    code ~ /^use[ ]+[A-Za-z_][a-z0-9_]*;/ ||
                    code ~ /^(impl|struct|enum|trait|mod)[ ]+.*[({;]/ ||
                    code ~ /^pub[ ]+[A-Za-z_]/ ||
                    code ~ /^return([ ]*;|[ ]+(Ok|Err|Some|None)\(|[ ]+[A-Za-z_][A-Za-z0-9_.:]*;)/ ||
                    code ~ /^else[ ]*\{/ ||
                    code ~ /^(for|while|loop|match)[ ]+[A-Za-z_(]/) {
                    flag("commented-out-code")
                }
            }

            # Lint suppressions and skipped tests, anywhere on the line.
            if (content ~ /#!?\[[ ]*allow[ ]*\(/) flag("allow-attr")
            if (content ~ /#!?\[[ ]*ignore/) flag("ignore-attr")
            if (content ~ /eslint-disable/) flag("eslint-disable")
            if (content ~ /@ts-ignore/) flag("ts-ignore")
            if (content ~ /\.skip\(/ || content ~ /^[ \t]*it\.skip\(/ ||
                content ~ /^[ \t]*test\.skip\(/) flag("skipped-test")

            nl++
        }

        { next }
    '
}

# Applies scripts/escapes-allow.txt to raw violations on stdin and prints the
# final "file:line: rule: text" report.
filter_allowed() {
    if [ -f "$allow_file" ]; then
        awk -v allow_file="$allow_file" '
            BEGIN { FS = "\t" }

            function allowed(file, entry) {
                if (substr(entry, length(entry), 1) == "*") {
                    prefix = substr(entry, 1, length(entry) - 1)
                    return index(file, prefix) == 1
                }
                if (substr(entry, length(entry), 1) == "/") {
                    return substr(file, 1, length(entry)) == entry
                }
                return file == entry || substr(file, 1, length(entry) + 1) == entry "/"
            }

            # Keyed on FILENAME, not FNR == NR: with no records at all in
            # the allowlist file, FNR == NR held for the first violation
            # too, which was then swallowed as an allowlist entry.
            FILENAME == allow_file {
                if ($0 == "" || $0 ~ /^[[:space:]]*#/) { next }
                entry = $0
                sub(/[[:space:]]{2,}.*$/, "", entry)
                i = index(entry, ":")
                if (i < 2) {
                    printf "check-escapes: bad allowlist entry: %s\n", $0 > "/dev/stderr"
                    exit_code = 1
                    next
                }
                allow_n++
                allow_path[allow_n] = substr(entry, 1, i - 1)
                allow_pat[allow_n] = substr(entry, i + 1)
                sub(/^[ \t]+/, "", allow_pat[allow_n])
                next
            }

            $0 in seen { next }
            { seen[$0] = 1 }

            {
                lineno = $2 + 0
                rule = $3
                text = $4
                for (k = 5; k <= NF; k++) { text = text "\t" $k }
                keep = 1
                for (j = 1; j <= allow_n; j++) {
                    if (allowed($1, allow_path[j]) && index(text, allow_pat[j]) > 0) {
                        keep = 0
                    }
                }
                if (keep) { printf "%s:%d: %s: %s\n", $1, lineno, rule, text }
            }

            END { exit exit_code }
        ' "$allow_file" -
    else
        awk '
            BEGIN { FS = "\t" }
            $0 in seen { next }
            { seen[$0] = 1 }
            {
                text = $4
                for (k = 5; k <= NF; k++) { text = text "\t" $k }
                printf "%s:%d: %s: %s\n", $1, $2 + 0, $3, text
            }
        ' -
    fi
}

violations="$(mktemp "${TMPDIR:-/tmp}/escape-routes.XXXXXX")"
raw="$(mktemp "${TMPDIR:-/tmp}/escape-routes.XXXXXX")"
tmp="$(mktemp "${TMPDIR:-/tmp}/escape-routes.XXXXXX")"
trap 'rm -f "$violations" "$raw" "$tmp"' EXIT INT TERM

case "${1:-}" in
    "")
        # The working tree and the commits share a diff base when HEAD has
        # moved past origin/main. At origin/main (on main or in a shallow
        # checkout) the working tree diffs against HEAD and, when history is
        # present, the commits against HEAD~1.
        base=""
        if git rev-parse -q --verify refs/remotes/origin/main >/dev/null 2>&1; then
            candidate="$(git merge-base refs/remotes/origin/main HEAD)"
            if [ "$candidate" != "$(git rev-parse HEAD)" ]; then
                base="$candidate"
            fi
        fi
        if [ -n "$base" ]; then
            committed_base="$base"
        elif git rev-parse -q --verify HEAD~1 >/dev/null 2>&1; then
            committed_base=HEAD~1
        else
            committed_base=""
        fi
        tree_base=""
        if [ -n "$base" ]; then
            tree_base="$base"
        elif git rev-parse -q --verify HEAD >/dev/null 2>&1; then
            tree_base=HEAD
        fi

        if [ -n "$tree_base" ]; then
            git diff --no-color -U0 --no-ext-diff "$tree_base" | detect >> "$raw"
        fi
        if [ -n "$committed_base" ]; then
            git diff --no-color -U0 --no-ext-diff "$committed_base" HEAD | detect >> "$raw"
        fi
        filter_allowed < "$raw" >> "$violations" || exit 1
        ;;
    --diff)
        if [ $# -eq 2 ] && [ -f "$2" ]; then
            detect < "$2" > "$tmp"
            filter_allowed < "$tmp" >> "$violations" || exit 1
        else
            usage
        fi
        ;;
    -h|--help)
        usage
        ;;
    *)
        usage
        ;;
esac

if [ -s "$violations" ]; then
    echo "Escape routes found in added lines:" >&2
    cat "$violations" >&2
    echo "See scripts/escapes-allow.txt and the plan's no-escape-routes rule." >&2
    exit 1
fi
