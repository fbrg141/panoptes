<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/logo-bone.svg">
    <img alt="Panoptes" src="docs/media/logo-pupil.svg" width="320">
  </picture>
</p>

<p align="center">
  <strong>A read-only watchroom for your coding agents.</strong><br>
  Every Pi session and every check your repositories already run, per project, in one window.
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="Platform: macOS 13+" src="https://img.shields.io/badge/platform-macOS%2013%2B-lightgrey.svg">
  <a href="https://github.com/earendil-works/pi"><img alt="Works with Pi" src="https://img.shields.io/badge/agent-Pi-6f42c1.svg"></a>
  <img alt="Built with Rust and GPUI" src="https://img.shields.io/badge/built%20with-Rust%20%C2%B7%20GPUI-orange.svg">
  <img alt="Status: early" src="https://img.shields.io/badge/status-early-yellow.svg">
</p>

## What it is

Panoptes is a small macOS app that watches the
[Pi](https://github.com/earendil-works/pi) coding agent work across your
projects. It reads two things:

- **Pi's sessions**, straight from Pi's own session files: which are running
  right now, which are idle, where each one ran and how many prompts it took.
- **The checks each repository already runs on itself**: its git hooks, its
  CI workflows, the commands its agent docs (`AGENTS.md`, `CLAUDE.md`,
  `.cursor/rules`) tell an agent to run, and the `test`, `lint` and
  `typecheck` scripts in its `package.json` or `Makefile`.

It shows them per project. Panoptes **only reads**: it never starts, drives
or changes an agent, a repository or a check. Sessions stay Pi's files and
checks stay the repository's own; the one file Panoptes writes is its list of
projects. ([Why it's built this way](docs/decisions.md#read-do-not-drive-the-watchroom).)

## What you see

- **A project is a set of folders.** New project (⌘N) offers every folder a
  Pi session ever started in, with its session count and the last day it was
  active. Check one or more, name it, and ⌘↵ creates it.
- **The sidebar.** Your projects with their folder and session counts. Under
  the current one, its folder tree (repositories carry a `git` badge) and its
  Pi sessions, each with the optic: running while its session file changed in
  the last 20 seconds, idle otherwise.
- **The check board.** One board per repository in the project: the checks
  found there, in columns by category (style, types, tests, build, security,
  history, runtime), each card with its name, command, what it does and the
  file it comes from. A summary line says how many checks there are, how many
  run before every push and again in CI, and how many only run by hand.

The app polls every two seconds and rebuilds a board only when one of the
files it was read from changes.

## Install

You need macOS 13 or later and [Pi](https://github.com/earendil-works/pi)
sessions to look at. Panoptes never runs `pi`; it reads the session folder
Pi writes (`~/.pi/agent/sessions` by default, or wherever
`PI_CODING_AGENT_SESSION_DIR`, `PI_CODING_AGENT_DIR` or Pi's `sessionDir`
setting puts it).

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
Tests run against fake Pi sessions and fixture repositories in `fixtures/`,
never against a real Pi or your home folder.

Commits follow [Conventional Commits](https://www.conventionalcommits.org/),
for example `feat(app): show a repository check board`. The `commit-msg`
hook checks the format and subject length; `.gitmessage.txt` explains the convention.
[AGENTS.md](AGENTS.md) is the contributor and agent guide,
[docs/decisions.md](docs/decisions.md) records the design decisions and
[docs/dependencies.md](docs/dependencies.md) the dependency policy.

### Layout

| Path | What it is |
|---|---|
| `crates/panoptes-harness` | Neutral session types (`SessionInfo`, `SessionState`, `SessionSource`) and the shared test fixtures |
| `crates/panoptes-pi` | The Pi adapter: finds Pi's session folder and reads its session files |
| `crates/panoptes-core` | Everything without a UI: the model, the folder index, ownership, folder trees, the project store and `checks/` (the read-only check scanners and board) |
| `crates/panoptes-app` | The GPUI app: state and the polling loop, the design system's components (`ds.rs`) and `views/` |
| `fixtures/` | Fake Pi sessions, fixture repositories and the expected scanner output and board |

Only Pi is supported. The app sees only the neutral session types, so
another agent needs a new adapter crate and nothing else.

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
`target/release/Panoptes_<version>_aarch64.dmg`: a branded window with the
app next to an Applications shortcut. It drives Finder to lay the window out,
so run it from a logged-in desktop session. Open a downloaded copy once to
check the Open Anyway flow, then attach the .dmg to a GitHub release tagged
`v<version>`.

## Contributing

Bug reports are welcome: please
[open an issue](https://github.com/fbrg141/panoptes/issues) with what you did,
what you expected and your Pi version.

## License

[MIT](LICENSE)
