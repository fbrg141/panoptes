# Fixtures

Test data for every crate. Rust tests reach it through the
`panoptes-fixtures` crate. Read it in place; never write into it.

- `home.json`: the fake home folder `FixtureHome` builds: folders,
  directories inside them and the repositories copied in.
- `repos/`: repositories to scan.
- `findings/`: the expected scanner, script-reader and alias output per
  repository.
- `boards/`: the expected board per repository.
