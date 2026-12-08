# Fixtures

Test data for every crate; see the Fixtures section of
[docs/swarm-plan.md](../docs/swarm-plan.md). Rust tests reach it through
`panoptes_harness::fixtures`. Read it in place; never write into it.

- `pi-sessions/`: a fake Pi session folder made by `generate.py` from the
  prototype's data; `manifest.json` says what it holds.
- `repos/`: repositories to scan.
- `findings/`: the expected scanner, script-reader and alias output per
  repository.
- `boards/`: the expected board per repository.
