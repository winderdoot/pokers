# Phase 2: Code owners and license

**Goal:** make it clear who reviews changes and how the code may be reused.

- [x] Add `.github/CODEOWNERS` with `@winderdoot` and `@Ale-Jez` as owners of everything.
- [x] Add the Apache License 2.0 as `LICENSE`.
- [x] Set `license = "Apache-2.0"` for all workspace crates.
- [x] README: add a license section. Audio assets and Slint keep their own licenses.

**Done when:** GitHub shows the license, and new pull requests request a review from the code owners.

**Note:** CODEOWNERS only requests reviews. Making them mandatory needs a branch protection rule on `master`, which only the repository admin can add.
