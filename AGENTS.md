# AGENTS.md

Instructions and project context for Gemini and other AI coding agents working in this repository.

## Project Overview

A **pure-Rust** poker table simulator with two primary modes:

1. **Interactive Desktop App**: Play poker locally against a mix of custom-implemented poker bots and LLM-powered bots at a configurable table.
2. **Headless Bot Simulation & Analytics**: Run large-scale, bot-only multi-table simulations and plot/analyze bot performance, playstyles, and poker statistics.

## Technology & Constraints

- **Language**: Rust only (no Python/JS/TS tooling or sidecars).
- **Architecture**: Clean separation between the **backend poker engine** (game rules, hand evaluation, table state, bots, simulation runner, statistics) and the **frontend UI**.
- **UI Framework**: [Slint](https://slint.dev/) under the **Royalty-Free license** (not currently planned for distribution; if shipped in the future, required Slint attribution will be added).

## Repository Layout

This project is organized as a **Cargo workspace**:

- `Cargo.toml` — Workspace root.
- `crates/poker-engine/` — Pure-Rust poker engine: cards, hand evaluation, table/betting rules, `Bot` trait, simulation runner, and statistics. Must not depend on Slint or UI types.
- `crates/poker-app/` — Slint desktop frontend (`build.rs`, `.slint` UI definitions, and app wiring).
- `docs/` — Requirements, architecture notes, and design specifications. Read relevant docs here before implementing new features.

*(Additional crates such as `crates/poker-bots` or `crates/poker-sim` may be split out later if LLM/network dependencies or headless CLI tooling grow large.)*

## Agent Guidelines

- **Read `docs/` first**: Check `docs/` for up-to-date requirements and design decisions before making architectural changes.
- **Keep engine and UI decoupled**: Game logic, hand evaluation, bot traits, and simulation code must never depend on Slint UI types.
- **Deterministic & testable core**: Keep RNG injectable/seedable in the poker engine so hands and simulations are reproducible and easy to unit test.
- **No secrets in repo**: Never commit API keys or credentials for LLM providers; load them from environment variables or untracked local config.
- **Verify changes**: Run `cargo test` and `cargo clippy` (once crates are initialized) after making Rust changes.
- **Use Git**: Always commit your changes automatically once a task is implemented and verified (do not wait to be asked). Group commits into logical units with helpful, concise commit messages (clear and informative, without being overly long), and leave unrelated untracked files out of commits.
