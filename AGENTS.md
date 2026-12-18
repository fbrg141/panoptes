# Agent guide

Panoptes is a macOS desktop app for the repositories your coding agents work
in. It reads the checks each repository already runs on itself and shows
them per project. It never starts, drives or changes an agent, a repository
or a check. It does not read agent sessions for now
([why](docs/decisions.md#no-session-integration-for-now)). It is one Rust
app with a GPUI UI;
[docs/decisions.md](docs/decisions.md) records why it is built this way.

## Layout

| Path | Owns |
|---|---|
| `crates/panoptes-core` | Everything without a UI: `model.rs` (the frozen contract), project counts, folder trees, the project store and `checks/` (the read-only check scanners and board) |
| `crates/panoptes-app` | The GPUI app: `state.rs` (the app's frozen contract), `store.rs` and `backend.rs` (state and the polling loop), `theme.rs` (colours and fonts), `ds.rs` (shared components), `views/` (rendering), `fixtures.rs` (the prototype as data) |
| `crates/panoptes-fixtures` | The shared test fixtures, a dev-dependency only: fixture repositories and a fake home folder |
| `fixtures/` | The fake home's layout, fixture repositories and the expected scanner output and board |

## Rules

- **Panoptes only reads.** No process is started and no file is written,
  except the project store (`panoptes-core/src/store.rs`). `sh
  scripts/check.sh` fails otherwise (`scripts/check-readonly.sh`).
- **The contracts are frozen.** `panoptes-core/src/model.rs`,
  `panoptes-app/src/state.rs` and `panoptes_core::checks::normalize_command`
  change only through the integrator, never in a task branch.
- **The lean mono look.** Black and bone, IBM Plex Mono for the chrome
  and Inter for prose, blue only for the selection bar and the one primary
  action, red only for failure, and the optic as the status mark
  ([why](docs/decisions.md#the-lean-mono-look)). Use the components in
  `ds.rs` first, then the palette in `theme.rs` and the type scale. No raw
  colours outside `theme.rs` and `optic.rs`, and no emoji. Sizes go through
  `crate::zoom::px`, so the window zooms.
- Logic goes where it can be tested without a window: the adapter, core,
  the app's store or a view's pure functions. Keep rendering thin.
- Add or update a test with every behaviour change. Test against `fixtures/`
  through `panoptes_fixtures`, never against the user's home folder.

## Knowledge base

[knowledge/](knowledge/) holds what Panoptes is, as facts: the ontology
(systems, objects, links, actions), each process (actors, paths,
lifecycles, synchronizations, rules, open questions) and where each
fact lives in code. Every fact is as-built, specified or open
([stages](knowledge/stages.yaml)).

- **Read it first.** Before a change, read the process the change
  touches and the ontology items in its `uses`.
- **Never invent a fact.** Add as-built facts only from code, with a
  binding in a realization file. Specified facts cite the owner's
  decision. Anything else is an open question with no suggested answer.
  As-built facts are only extended, and a contradiction becomes a
  question.
- **Log every use.** Append one entry to
  [knowledge/usage-log.yaml](knowledge/usage-log.yaml) in the same
  commit as your work, whether the knowledge base helped or not. Never
  edit or remove an earlier entry.

## Dependencies

Follow [the dependency policy](docs/dependencies.md) when adding, updating or
auditing dependencies. Include the resulting `Cargo.lock` change with every
update and never edit its generated entries by hand. Keep routine updates
separate from features and review a new direct dependency's maintenance,
license, features and transitive cost.

Leave advisory auditing in `.github/workflows/audit.yml`; do not make
`scripts/check.sh` or the pre-push hook download an advisory database. Never
suppress an advisory without recording its ID, justification, tracking issue,
owner and expiry date in the workflow.

`gpui-kit` stays exactly pinned between deliberate upgrades. For every
update, run `sh scripts/check.sh` and manually smoke-test GPUI or other
high-impact runtime updates.

## Before you finish

Run `sh scripts/check.sh`. It runs Rust formatting, clippy (warnings are
errors), every test, the commit-message tests, the escape-route check and the
read-only check; the pre-push hook and CI run it too. `cargo fmt --all` fixes
formatting.
