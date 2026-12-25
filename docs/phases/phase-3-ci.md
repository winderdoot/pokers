# Phase 3: Continuous integration

**Goal:** check every pull request, and every push to `master`, automatically.

- [x] Fix the existing Clippy warning (`manual_slice_fill` in `active_table/mod.rs`).
- [x] Add `.github/workflows/ci.yml`, running Clippy (warnings are errors) and all tests on Linux and Windows.

**Done when:** the workflow passes on both systems on GitHub.

**Left out:** a `cargo fmt --check` step. The code is not fully formatted today, so it needs a separate formatting-only pull request first.
