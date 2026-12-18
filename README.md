# Panoptes

> **Retired and archived (December 2026).** Panoptes is no longer developed.
> Agent-driven verification skills, where the agent itself builds and runs the
> checks for each change and hands back the evidence, made a separate
> dashboard of every check unnecessary: users need the evidence, not the whole
> stack of checks. The repository stays up as a record of the work: a native
> macOS app in Rust and GPUI, releases up to v0.6.0, and the project ontology
> in [`knowledge/`](knowledge/). Issues and pull requests are closed to new
> activity.

A read-only watchroom for the repositories your coding agents work in: every
check your repositories already run, per project, in one window. macOS 13+,
MIT licensed, early.

## What it is

Panoptes is a small macOS app that shows, per project, **the checks each
repository already runs on itself**: its git hooks, its CI workflows, the
commands its agent docs (`AGENTS.md`, `CLAUDE.md`, `.cursor/rules`) tell an
agent to run, and the `test`, `lint` and `typecheck` scripts in its
`package.json` or `Makefile`.

Panoptes **only reads**: it never starts, drives or changes an agent, a
repository or a check. Checks stay the repository's own; the one file
Panoptes writes is its list of projects
([why it's built this way](docs/decisions.md#read-do-not-drive-the-watchroom)).
It does not read agent sessions for now
([why](docs/decisions.md#no-session-integration-for-now)).

## What you see

- **New project (⌘N).** Add folders (⌘O) opens the system folder picker;
  every folder you pick is listed and checked. Name the project and ⌘↵
  creates it.
- **The sidebar.** Your projects, each with its folder count, an always
  visible **All repositories** row, the flat list of the repositories inside
  it (they carry a `git` badge) and a **Folders** disclosure holding the
  folder tree. Click a repository to show only its checks. The filter field
  (⌘P) narrows every project to the repositories that match.
- **The project page.** The project's name and how many folders and git
  repositories it holds, a search over repositories, checks and sources, a
  **Graph**/**Table** toggle, and a chip per trigger with the number of
  checks carrying it. The search, the chips and a category narrow every view
  at once and say how many of the project's checks are left; Clear filters
  goes back to all of them.
- **Every repository.** In Graph, each repository linked to the categories
  it has checks in, one edge and count per category, and the same rows as a
  compact list under it. In Table, the same as a matrix: a row per
  repository, a column per category (style, types, tests, build, security,
  history, runtime), a count in each cell, `–` where a repository has no
  check in that category and `?` where it has not been scanned.
- **One repository.** In Graph, three lanes: the source files the checks
  were found in, the checks, and the triggers each check carries. In Table,
  the same checks in columns by category. The header says how many checks
  the repository has, how many run before every push and again in CI and how
  many only by hand, and the `N files` disclosure lists every file that was
  scanned. Selecting a node, a cell or a card opens its detail: a check's
  command, what it does, every source with its note; a source's or a
  trigger's checks; a repository's counts.
- **Keyboard.** Every node, card and control is a tab stop, and Enter or
  Space does what a click does. Escape undoes one step at a time: the remove
  confirmation, the sidebar's filter, the page's search, the detail panel,
  the filters, an open file list, then the selected repository.

The graphs and counts describe what each repository has set up, never what
passed: none of it is a run or a result. The app polls every two seconds and
rebuilds a board only when one of the files it was read from changes.

## Install

You need macOS 13 or later.

### Build from source

You need Rust (via [rustup](https://rustup.rs)) and Xcode with its Metal
toolchain.

```bash
git clone https://github.com/fbrg141/panoptes.git
cd panoptes
sh scripts/install-app.sh
```

`scripts/install-app.sh` builds a release, signs it ad hoc, installs it to
`/Applications/Panoptes.app` and opens it. A build you made yourself never
gets the download flag, so macOS doesn't ask. Run it again after `git pull`
to update; it quits a running Panoptes first.

### Download

Releases are published as `Panoptes_<version>_aarch64.dmg` on the
[releases page](https://github.com/fbrg141/panoptes/releases) for Apple
Silicon Macs. Open the .dmg and drag Panoptes to Applications. The app is
signed ad hoc, not notarized, so the first time macOS refuses to open it: go
to System Settings → Privacy & Security and click **Open Anyway** next to
Panoptes, or clear the download flag in Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/Panoptes.app
```

## Where your data lives

| | Installed app | `cargo run -p panoptes-app` |
|---|---|---|
| Projects | `~/Library/Application Support/Panoptes/projects.json` | `…/Panoptes/dev/projects.json` |

That file is the only thing Panoptes writes. A debug build keeps its own, so
development never touches the installed app's projects.

## Development

Install [gitleaks](https://github.com/gitleaks/gitleaks) for secret scanning,
then enable the repository's Git hooks:

```bash
brew install gitleaks
sh scripts/setup.sh   # once per clone: enable Git hooks and the commit template
cargo run -p panoptes-app
sh scripts/check.sh   # formatting, clippy, every test and the repository checks
```

`scripts/check.sh` runs Rust formatting, clippy (warnings are errors), every
test, the commit-message tests, the escape-route check (no TODOs, lint
suppressions or skipped tests) and the read-only check (no process started
and no file written outside the project store). The pre-push hook and CI run
it too; the pre-commit hook scans staged changes for secrets with gitleaks.
Tests run against a fake home folder and fixture repositories in
`fixtures/`, never against your home folder.

Commits follow [Conventional Commits](https://www.conventionalcommits.org/),
for example `feat(app): show a repository check board`. The `commit-msg`
hook checks the format and subject length; `.gitmessage.txt` explains the convention.
[AGENTS.md](AGENTS.md) is the contributor and agent guide,
[docs/decisions.md](docs/decisions.md) records the design decisions and
[docs/dependencies.md](docs/dependencies.md) the dependency policy.

### Layout

| Path | What it is |
|---|---|
| `crates/panoptes-core` | Everything without a UI: the model, project counts, folder trees, the project store and `checks/` (the read-only check scanners and board) |
| `crates/panoptes-app` | The GPUI app: state and the polling loop, colours and fonts (`theme.rs`), shared components (`ds.rs`), the page's filters, matrix and graphs (`project_graph.rs`) and `views/` |
| `crates/panoptes-fixtures` | The shared test fixtures (a dev-dependency only) |
| `fixtures/` | The fake home's layout, fixture repositories and the expected scanner output and board |

### Releasing

Bump the version in the workspace `Cargo.toml`, then on an Apple Silicon Mac
run:

```bash
sh scripts/check.sh
sh scripts/install-app.sh --no-open
sh scripts/make-dmg.sh
```

The install script leaves the ad hoc signed `Panoptes.app` in
`target/release/`, and `make-dmg.sh` packs it into
`target/release/Panoptes_<version>_aarch64.dmg`, a plain volume with the app
and an Applications shortcut. Open a downloaded copy once to
check the Open Anyway flow, then attach the .dmg to a GitHub release tagged
`v<version>`.

## Contributing

Bug reports are welcome: please
[open an issue](https://github.com/fbrg141/panoptes/issues) with what you did,
what you expected and your macOS version.

## License

[MIT](LICENSE)
