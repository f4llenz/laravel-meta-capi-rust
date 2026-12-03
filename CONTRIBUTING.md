# Contributing

Run the checks CI runs before you open a pull request, with `CI=1` set: `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings`, `cargo check --lib`, `cargo test` and
`RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`. The tests need no services: they fake Meta's API, and the
queue tests use SQLite in a temporary directory.

- Each `rust` block in the README is a doctest. Mark a block `no_run` when it needs an application.
- Behaviour that differs from Meta's parameter builder library or from Meta's doc page goes in a
  differences table in the README, with a test.
- Add a line to `CHANGELOG.md` under `## Unreleased`.
- Normalisation follows a set of test vectors that is shared with the sibling packages.
  `tests/fixtures/normalization-vectors.json` is a copy of it. Do not edit the copy by hand: a change to
  normalisation starts in the shared vectors, then the copy is replaced and the crate is fixed until every case
  passes. Without `CI`, the test `vendored_copy_matches_the_shared_file` compares the copy with the file that
  `META_CAPI_SHARED_VECTORS` names, and fails when the variable is not set.
