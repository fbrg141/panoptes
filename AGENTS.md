# Agent guide

Panoptes is a macOS desktop app that watches coding agents. It reads Pi's
sessions and the checks each repository already runs on itself, and shows
them per project. It never starts, drives or changes an agent, a repository
or a check. It is one Rust app with a GPUI UI. The current build plan is
[docs/swarm-plan.md](docs/swarm-plan.md); [docs/decisions.md](docs/decisions.md)
records why it is built this way.

## Layout

| Path | Owns |
|---|---|
| `crates/panoptes-harness` | Neutral session types (`SessionInfo`, `SessionState`, `SessionSource`) and the shared test fixtures (`fixtures` feature) |
| `crates/panoptes-pi` | The Pi adapter: finds Pi's session folder and reads its session files |
| `crates/panoptes-core` | Everything without a UI: `model.rs` (the frozen contract), the folder index, ownership, folder trees, the project store and `checks/` (the read-only check scanners and board) |
| `crates/panoptes-app` | The GPUI app: `state.rs` (the app's frozen contract), `store.rs` and `backend.rs` (state and the polling loop), `ds.rs` (design system components), `views/` (rendering), `fixtures.rs` (the prototype as data) |
| `crates/panoptes-app/assets` | The design system's tokens (`tokens.json`) and fonts; `src/design_assets.rs` holds its icons and logos |
| `fixtures/` | Fake Pi sessions, fixture repositories and the expected scanner output and board |

## Rules

- **Panoptes only reads.** No process is started and no file is written,
  except the project store (`panoptes-core/src/store.rs`). `sh
  scripts/check.sh` fails otherwise (`scripts/check-readonly.sh`).
- **Harness details stay inside their adapter.** Nothing Pi-specific (its
  entry format, file layout, environment variables) may appear outside
  `panoptes-pi`. If the app needs something new, add a neutral type to
  `panoptes-harness` and map it in the adapter.
- **The contracts are frozen.** `panoptes-core/src/model.rs`,
  `panoptes-app/src/state.rs` and `panoptes_core::checks::normalize_command`
  change only through the integrator, never in a task branch.
- **Style only through the design system.** Use its components in `ds.rs`
  first, then the palette's tokens and the type scale. No raw colours and no
  emoji. Sizes go through `crate::zoom::px`, so the window zooms. A session's
  state shows as the optic, running or idle.
- Logic goes where it can be tested without a window: the adapter, core,
  the app's store or a view's pure functions. Keep rendering thin.
- Add or update a test with every behaviour change. Test against `fixtures/`
  through `panoptes_harness::fixtures`, never against a real Pi or the
  user's home folder.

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
