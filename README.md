# Panoptes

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

- **A project is a set of folders.** In New project (⌘N), Add folders (⌘O)
  opens the system folder picker. Every folder you pick is listed and
  checked; name the project and ⌘↵ creates it.
- **The sidebar.** Your projects with their folder counts, and under each
  its folder tree (repositories carry a `git` badge). Click a repository to
  show only its checks. The filter field narrows every project to its
  repositories: type a name or path and only the matching repositories
  stay, without their folders.
- **The check board.** One board per repository in the project, in columns
  by category (style, types, tests, build, security, history, runtime),
  each card with its name, command, what it does and the file it comes
  from. A summary line says how many checks there are, how many run before
  every push and again in CI, and how many only run by hand. Select one
  repository and only its board is shown; All repositories goes back.

The app polls every two seconds and rebuilds a board only when one of the
files it was read from changes.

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
| `crates/panoptes-app` | The GPUI app: state and the polling loop, colours and fonts (`theme.rs`), shared components (`ds.rs`) and `views/` |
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
