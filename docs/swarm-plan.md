# Watchroom swarm plan

The build plan for the pivot: ship the [verify prototype](prototype.html) as
a real GPUI app. Panoptes **reads**; it never starts, drives or changes an
agent, a repository or a check. This file is the swarm's spec and is deleted
when the board is empty.

## Scope

In scope, exactly the prototype:

- **Welcome.** Optic, "Start with a project", a New project button and ⌘N.
- **New project, in place.** A search box over every folder a Pi session ever
  started in (session count, last active day). Click or Enter checks a
  folder (Enter checks the first match and clears the query). The name field
  defaults to the first checked folder's name. A live line says how many Pi
  sessions already ran there. ⌘↵ creates, Esc leaves.
- **Sidebar.** Projects (name, folder and session counts), each project's
  folder tree with expand/collapse and a `git` badge on repositories, then
  its Pi sessions with the optic (running or idle) and prompt count.
- **Project page.** "N folders · M git repos", then one verification board
  per folder: the checks found in the repository, in columns by category,
  each card with name, command, what it does and its source file, under a
  summary line ("11 checks · 7 run before every push and again in CI · 1
  only by hand").

Out of scope: running checks, flagging agent claims, Claude Code or any
harness other than Pi, conversation views, adding a folder where no Pi
session ever ran, anything that writes to a repository.

Decided: the name stays Panoptes, no crate or repository renames. A session
is Running when its file changed in the last 20 s, else Idle. New project
lists only folders where a Pi session has run. Claude Code support and claim
detection are deleted, not parked.

## What the cut kept

`pre-pivot` tags the tree before the cut (`git show pre-pivot:<path>` reads
any deleted file). Kept: Pi's session listing (`panoptes-pi/src/sessions.rs`,
`locate.rs`), the manifest parsers (`panoptes-core/src/checks/discover.rs`),
the design system (`ds.rs`, `theme.rs`, `assets/`), the window entry
(`main.rs`, `assets.rs`, `zoom.rs`) and the repository gates
(`scripts/check.sh`, the escape-route check, hooks, CI). Everything that drove
an agent, wrote to a repository or served another harness is gone.

## Architecture

`panoptes-harness` (neutral session types) ← `panoptes-pi` (Pi as a session
source) ← `panoptes-core` (model, folders, ownership, tree, store, checks; no
UI) ← `panoptes-app` (GPUI; a library plus the `panoptes` binary, so views are
built and tested before `main.rs` uses them).

**Data flow.** A backend worker thread polls every 2 s: the session source
rescans (its cache skips unchanged files), the folder index is recomputed,
boards are rebuilt only for repositories whose scanned files changed (mtime),
and one `Snapshot` goes to the UI. Trees are listed lazily on expand. Nothing
runs a process.

## Contracts (frozen)

Every task codes against these files. A task never edits them; a change goes
through the integrator.

- [`crates/panoptes-core/src/model.rs`](../crates/panoptes-core/src/model.rs):
  sessions, folders, projects, tree nodes, check findings, the
  `CheckScanner`, `ScriptReader` and `AliasResolver` traits, boards and the
  `Snapshot`. The session types (`SessionState`, `SessionInfo`,
  `SessionSource`) live in `panoptes-harness` so the Pi crate can implement
  them, and are re-exported from `model`.
- `panoptes_core::checks::normalize_command`: the one command normalization
  every scanner, the script reader and the board use.
- [`crates/panoptes-app/src/state.rs`](../crates/panoptes-app/src/state.rs):
  the user's `Action`s, `Dispatch`, `Screen` and the plain models each view
  renders (`SidebarModel`, `NewProjectModel`, `ProjectPage`).

Changes from the draft plan, made in task 0: `ScriptStep` carries its `file`
(steps come from several scripts); `AliasResolver` is a trait so the board
does not depend on task 9's code; the session types moved to the harness
crate; the app gained `state.rs`.

## Rules every task follows

- **Running**: the session file changed in the last 20 s.
- **Ownership**: a session belongs to the deepest project folder that
  contains its `cwd`; `~` (the home folder) matches only itself. A project's
  repository count is the number of distinct git repositories among its
  folders and their direct child directories.
- **Folder index**: one entry per distinct session `cwd`, with its session
  count and newest `updated_at`, newest first. Leaves out worktrees (a `.git`
  *file* whose `gitdir:` points into a `worktrees/` folder) and temp paths
  (under `/tmp`, `/private/tmp`, `/var/folders` or `/private/var/folders`).
  `is_git`: the folder has a `.git` directory or file.
- **Trees**: directories only, sorted by name; dot-folders included except
  `.git`; `node_modules` and `target` skipped; at most 200 children. A node
  `is_git` when it has a `.git` directory or file, and `has_children` when it
  has at least one listable child. An unreadable directory lists nothing.
- **Project store**: JSON in the app support folder, written atomically
  (temp file, then rename). A corrupt file is moved aside to `.bak` and the
  app starts with no projects. `store.rs` is the only non-test code that
  writes a file.
- **Read-only is a test**: `scripts/check-readonly.sh` fails the build when
  non-test code outside `panoptes-core/src/store.rs` (and the shared test
  fixtures) names a process or a file-writing call.

### Checks

Scanners emit raw `CheckFinding`s, sorted by source file, line, command and
trigger. Every command is passed through `normalize_command`. Paths in a
`SourceRef` are relative to the repository root.

- **Script reader (task 6)**. `steps(repo, script)` reads a shell script into
  its commands with line numbers. Skipped lines: blank, comments, the shebang,
  `set`, `echo`, `printf`, `cd`, `unset`, `export`, `trap`, `exit`, `return`,
  `true`, `:`, variable assignments (`NAME=...`), tests (`[`, `[[`, `test`)
  and the `if`/`then`/`elif`/`else`/`fi` keywords lines. A script that is not
  a plain list of commands returns `None`: one with a function (`name() {`),
  a brace or parenthesis block, a heredoc (`<<`), `case`, `for`, `while`,
  `until`, `do`/`done`, or a quote left open at the end of a line (a
  multi-line `awk '...'`). A missing file returns `None`. A step that calls a
  local script (`sh x`, `bash x`, `./x`, with `exec` or the `$root` and
  `$(dirname "$0")` prefixes, resolved from the repository root) is replaced
  by that script's steps when they are `Some`, up to depth 3; otherwise it
  stays as the call, normalized to `sh <repo-relative path>`. Each step
  records the file and line it is written on.
- **CI (task 7)**. `.github/workflows/*.yml` and `*.yaml`: every `run:` step,
  one finding per command line (a `run: |` block gives one per line, each
  with its own line number). A workflow triggered by `push` or
  `pull_request` gives `Ci`; one with `schedule` gives `Scheduled` too (two
  findings, same line). Setup commands are skipped: `pip install`,
  `npm ci`, `npm install`, `pnpm install`, `yarn install`, `bun install`,
  `apt-get`, `brew install`, `cargo install`, `uv sync`, `poetry install`,
  `bundle install`, `go mod download`. A step `name:` becomes the label.
- **Hooks (task 8)**. Hook directory: `core.hooksPath` from `.git/config`
  (read as a file, no git process), else `.githooks/`, else `.husky/`, else
  `.git/hooks/` (ignoring `*.sample`). Each hook file named `pre-commit` or
  `commit-msg` gives `Commit`, `pre-push` gives `Push`; the finding's
  command is `sh <hook path>`, line `None`, so the board expands it through
  the script reader. `lefthook.yml` and `.pre-commit-config.yaml` give one
  finding per configured command (lefthook `run:`; pre-commit `entry:` for a
  local hook, else the hook `id`, with `name:` as the label), on the line
  that declares it; stage `pre-push` gives `Push`, otherwise `Commit`.
- **Manifests (task 9)**. `AliasResolver::resolve` turns `npm run x`,
  `npm test`, `pnpm x`, `pnpm run x`, `yarn x`, `bun run x` into the
  `package.json` script body and `make x` into the target's recipe lines
  (joined with ` && `), or `None`. The scanner adds a `ByHand` finding for
  each `package.json` script and `Makefile` target named `test`, `lint` or
  `typecheck`, as the package manager runs it (`npm run test`, see
  `discover.rs`), on the line that defines it. Never Cargo, Go or pyproject
  conventions.
- **Agent docs (task 10)**. `AGENTS.md`, `CLAUDE.md` and `.cursor/rules/*`:
  every code span and every line of a fenced block that starts with a known
  runner (`sh`, `bash`, `cargo`, `npm`, `npx`, `pnpm`, `yarn`, `bun`,
  `make`, `pytest`, `go`, `node`, `uv`, `python`). Trigger `AgentsTold`. The
  note is the clause right after a code span when it starts with "when",
  "after", "before", "if", "whenever", "once" or "until", up to the next
  `,`, `;` or `.`, with line breaks joined by spaces; otherwise none.
- **Board (task 11)**. `build_board(repo, findings, &dyn ScriptReader, &dyn
  AliasResolver) -> CheckBoard`:
  1. A finding whose command calls a local script is expanded with the
     reader when it returns `Some`: each step becomes a finding with the
     step's command, the original trigger and the step's file and line (no
     note). Otherwise the finding stays.
  2. Each command is resolved through the alias resolver (when it resolves)
     and normalized.
  3. Findings with the same command merge: triggers are unioned, sources are
     unioned, sorted by file then line, without duplicates.
  4. `ByHand` is dropped when `Commit`, `Push`, `Ci` or `Scheduled` is
     present, and added when none is.
  5. Name, category and what come from the known-tool table
     (`known_tools.rs`), matched on the command's first words. A local
     script call not in the table is named from its file stem (`check-`
     dropped; `test-x` becomes `x tests`; `-` becomes a space), its category
     comes from the stem (`test`/`spec` Tests, `type` Types, `build` Build,
     `secret`/`leak`/`audit`/`vuln` Security, `commit`/`msg` History,
     `lint`/`format`/`fmt`/`style`/`escape` Style, else Runtime, checked in
     that order), and its what is the first sentence of the script's header
     comment, empty when the script is missing. Any other unknown command is
     named by its first word and goes to Runtime with an empty what.
  6. Columns in `Category` order, empty ones left out; checks in a column
     sorted by their first source. `summary`: total, checks with both `Push`
     and `Ci`, checks with `ByHand`. `scanned`: every source file of every
     finding and every check, sorted, without duplicates.

  The table includes at least rustfmt, clippy, eslint, prettier, biome,
  tsc, jest, vitest, pytest, go test, ruff, mypy, gitleaks, cargo audit,
  npm audit and commitlint. For the panoptes fixture it must give:
  `cargo fmt` rustfmt / Style / "Formatting."; `cargo clippy` clippy / Style
  / "Lints; warnings are errors."; `cargo test` rust tests / Tests / "The
  Rust tests."; `node --test` node tests / Tests / "Node's built-in test
  runner."; `gitleaks` gitleaks / Security / "Secrets in staged changes.";
  `cargo audit` cargo audit / Security / "RustSec advisories in
  Cargo.lock.".

The expected panoptes board, `fixtures/boards/panoptes.json`, has 11 checks,
not the prototype's 10: the prototype merged the two script test suites into
one card and wrote repository-specific names and descriptions by hand. The
board follows the rules above instead; the views render whatever it holds.

## Fixtures

Written in task 0; read them in place, never write into them. Rust tests
reach them through `panoptes_harness::fixtures` (enable the harness's
`fixtures` feature as a dev-dependency, as every crate already does).

- `fixtures/pi-sessions/`: a fake Pi session folder with the prototype's 26
  folders and 8 recent sessions plus filler sessions (284 files), made by
  `generate.py`. `manifest.json` holds the expected folders, the recent
  sessions, the excluded folders and every file's mtime.
  `FixtureHome::new()` builds a home folder on disk from it under
  `target/fixture-homes` (not `/tmp`, since temp paths are excluded): session
  files with `@HOME@` replaced and their mtimes set, every folder created
  (with `.git` for repositories), the tree directories, the panoptes fixture
  repository copied into `~/code/personal/panoptes`, and one worktree. No
  session is running until a test calls `touch(id)`.
- `fixtures/repos/{panoptes,node-husky,python-precommit,empty}`: repositories
  to scan. `panoptes` is this repository's hooks, workflows, `scripts/check*.sh`,
  `AGENTS.md` and `Cargo.toml` from `pre-pivot`, with `AGENTS.md` trimmed so
  each command is mentioned the way the board expects.
- `fixtures/findings/<repo>.json`: what each scanner must return per
  repository (`hooks`, `ci`, `agents`, `manifests`), what the script reader
  returns per script (`scripts`, `null` for `None`) and what the alias
  resolver returns (`aliases`). These are both the scanners' expected output
  and the board's input.
- `fixtures/boards/panoptes.json`: the expected board for the panoptes
  fixture (`repo` is empty; set it before comparing).
- `crates/panoptes-app/src/fixtures.rs`: the prototype as a `Snapshot`
  (`snapshot()`, `empty_snapshot()`), the panoptes board and the tree
  children, for view tests and screenshots.

## Tasks

After task 0, tasks 1 to 16 run at once: each owns its files and tests
against the fixtures, never against another task's code. Task 17 wires them
together, task 18 finishes. Size: S under 200 changed lines, M 200 to 400,
L over 400.

| # | Task | Owns (only these files) | Done when | Size |
|---|---|---|---|---|
| 0 | Pivot cut and contracts | whole repository | `pre-pivot` tag; dropped code deleted; `model.rs`, `state.rs`, fixtures and `app/src/fixtures.rs` committed; app opens an empty window; `sh scripts/check.sh` green; `docs/revamp-plan.md` deleted, this file committed | L |
| 1 | Folder index | `core/src/folders.rs` | From the fixture home's sessions, returns the manifest's 26 folders with counts and last active, newest first; worktree and temp paths excluded; `is_git` set | S |
| 2 | Pi session source | `pi/src/source.rs`, `pi/src/sessions.rs` | `PiSource: SessionSource` over the fixture home returns every session with title, prompt count (user messages) and cwd; a touched file reads `Running`, others `Idle`; a second scan re-reads only changed files | M |
| 3 | Ownership and rollups | `core/src/ownership.rs` | `owner(cwd, folders)` picks the deepest folder, `~` exact only (property test); `sessions_of` and a project's folder, session and repository counts match the prototype header for the `#created` project | S |
| 4 | Folder tree | `core/src/tree.rs` | `children(path)` follows the tree rules; unreadable directory gives an empty list, never an error | S |
| 5 | Project store | `core/src/store.rs` | Projects load and save as JSON; atomic write; a corrupt file is kept as `.bak` and the store starts empty; add, rename, remove tested | S |
| 6 | Script reader | `core/src/checks/scripts.rs` | A `ScriptReader` that returns `fixtures/findings/*.json` `scripts` for every listed script | M |
| 7 | CI scanner | `core/src/checks/ci.rs` | A `CheckScanner` whose output equals each fixture's `ci` findings | M |
| 8 | Hook scanner | `core/src/checks/hooks.rs` | A `CheckScanner` whose output equals each fixture's `hooks` findings; `core.hooksPath` tested with its own temporary `.git/config` | M |
| 9 | Manifest aliases | `core/src/checks/manifests.rs` | An `AliasResolver` matching each fixture's `aliases`, and a `CheckScanner` matching its `manifests` findings | S |
| 10 | Agent-docs scanner | `core/src/checks/agents.rs` | A `CheckScanner` whose output equals each fixture's `agents` findings | M |
| 11 | Board assembly | `core/src/checks/board.rs`, `core/src/checks/known_tools.rs` | `build_board` over the panoptes fixture findings, with a reader and resolver backed by the fixture JSON, equals `fixtures/boards/panoptes.json` | L |
| 12 | Shell and design system | `app/src/main.rs`, `ui.rs`, `theme.rs`, `ds.rs`, `assets/tokens.json`, `views/optic.rs`, `views/welcome.rs`, `views/toast.rs` | Title bar with crumb, 260 px sidebar plus main, the prototype palette (#000, #F1EDE4, #2A38FF) and fonts, the optic taken from the pre-pivot sidebar with running and idle states, the welcome hero, the toast; a GPUI test renders the welcome screen | M |
| 13 | New-project view | `app/src/views/new_project.rs` | Renders a `NewProjectModel`: search filters as you type; click or Enter checks (Enter checks the first match and clears the query); rows with session count and day; name defaults to the first folder; live "N Pi sessions already ran" line; ⌘↵ dispatches `CreateProject`, Esc `LeaveNewProject`; GPUI tests for each key | M |
| 14 | Sidebar view | `app/src/views/sidebar.rs` | Renders a `SidebarModel`: project rows with counts and the current marker, tree rows with ▸/▾ and the `git` badge dispatching `ToggleTree`, sessions with the optic and "running · 24 prompts"; keyboard focus keeps its place after expand | M |
| 15 | Board view | `app/src/views/board.rs` | Renders a `ProjectPage`: header "N folders · M git repos"; per folder the summary line, sources, columns with counts and cards (name, command, what, source); empty columns hidden; a "no checks found" state and a not-scanned state; scrolls sideways when columns overflow | M |
| 16 | App state and backend loop | `app/src/store.rs`, `app/src/backend.rs` | A 2 s poll on a worker thread over injected sources (session source, folder index, board builder, project load/save, tree listing) builds a `Snapshot`; boards rebuild only when a scanned file's mtime changes; the store applies every `Action` and holds the `Screen`, expanded folders, tree children and toast; a GPUI test drives `CreateProject` and sees the project in the snapshot | M |
| 17 | Wire-up | `app/src/workspace.rs`, `app/src/main.rs` (wiring only), `core/src/checks/mod.rs` (a `scan_repo` combining the scanners) | Real sources: creating a project from `panoptes` and `brenock.one.prototypes` shows both trees, live sessions and the panoptes board; a new Pi session appears within 4 s | M |
| 18 | Finish | `README.md`, `docs/`, `scripts/` | README describes the watchroom; `docs/decisions.md` records the pivot; `smoke.sh` and dead escape allowances removed; release build and DMG script still work | S |

Paths: `core` is `crates/panoptes-core`, `pi` is `crates/panoptes-pi`, `app`
is `crates/panoptes-app`. Each owned file already exists as a stub with its
`mod` line in place.

## Swarm rules

- **One integrator** merges and pushes `main`. Implementers never touch
  `main`, the contracts or another task's files.
- **Branch per task.** Each implementer works in its own git worktree on
  `w/<nn>-<slug>` from the post-cut `main`. No pull requests: the
  integrator reviews the branch, merges it locally, runs `sh scripts/check.sh`
  and pushes `main`.
- **File ownership is the lock.** A task edits only its Owns column. Needing
  another file, or a contract change, means it stops and reports what and
  why.
- **Tests before done.** Unit tests against the fixtures; UI tasks add GPUI
  tests rendering `fixtures.rs` data. `sh scripts/check.sh` green on the
  branch. No skipped tests and no lint suppressions (the escape-route check
  enforces this).
- **Review then merge.** The integrator checks each branch against its Done
  when row and `AGENTS.md`.
- **Small diffs.** Over 400 changed lines, a task is split before review.
- **Commits** follow `.gitmessage.txt`, with no Claude attribution or
  session links (the repository is public).
