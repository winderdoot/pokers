# Developing External & Private Bots (`pokers-hidden` Guide)

This guide explains how to develop custom or private poker bots in a **separate repository** (for example, a private team repository named `pokers-hidden`) while continuing to use `pokers`'s engine, baseline bots, duplicate-deal simulation harness, and Slint **Simulation Lab** GUI — **without** committing proprietary bot code, third-party tournament SDKs, or secrets to this public repository.

---

## 1. Two-Repository Layout

```text
[PUBLIC]  github.com/winderdoot/pokers  (Apache-2.0)
├── crates/poker-engine/      # Canonical Bot trait, PlayerView, Table, duplicate sim, stats
├── crates/poker-bots/        # Public baseline gauntlet (opt-in feature "llm")
└── crates/poker-app/         # Slint desktop app + Simulation Lab (library + binary)

[PRIVATE] pokers-hidden  (collaborators only)
├── Cargo.toml                # Pinned Git dependencies on pokers
├── crates/hidden-bots/       # Proprietary Bot implementations
├── crates/hidden-sim/        # Headless CLI benchmarks & version-vs-version runs
├── crates/hidden-app/        # Thin launcher passing hidden bots into poker_app::run_app(...)
└── <external-sdk-adapter>/   # Standalone package (excluded from workspace; Docker-only if untrusted)
```

---

## 2. Implementing a Bot

Implement [`poker_engine::Bot`](../crates/poker-engine/src/bot/mod.rs) directly — no local adapter layer is required:

```rust
use std::time::Duration;
use poker_engine::{Bot, PlayerAction, PlayerView};
use rand::RngCore;

pub struct MyBot {
    // Optional per-match state
}

impl Bot for MyBot {
    fn name(&self) -> &str {
        "My Bot"
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        if legal.can_check {
            PlayerAction::Check
        } else {
            PlayerAction::Call
        }
    }

    /// Called before every new match or duplicate mirror-match so stateful bots reset cleanly.
    fn on_new_match(&mut self) {}

    /// Optional time-budgeted hook for anytime/search bots.
    /// Defaults to ignoring `budget` and calling `decide`.
    fn decide_with_budget(
        &mut self,
        view: &PlayerView,
        rng: &mut dyn RngCore,
        _budget: Option<Duration>,
    ) -> PlayerAction {
        self.decide(view, rng)
    }
}
```

---

## 3. Depending on `pokers` from `pokers-hidden`

Pin dependencies to an exact Git commit in `pokers-hidden/Cargo.toml` so every collaborator builds reproducibly:

```toml
[workspace]
members = [
    "crates/hidden-bots",
    "crates/hidden-sim",
    "crates/hidden-app",
]
resolver = "2"

[workspace.dependencies]
poker-engine = { git = "https://github.com/winderdoot/pokers.git", rev = "<commit-sha>" }
poker-bots   = { git = "https://github.com/winderdoot/pokers.git", rev = "<commit-sha>", default-features = false }
poker-app    = { git = "https://github.com/winderdoot/pokers.git", rev = "<commit-sha>" }
```

- Using `default-features = false` on `poker-bots` disables the `llm` feature (`ureq`, `serde`, `serde_json`), producing a minimal pure-Rust offline dependency tree suitable for sandboxed deployment.

### Local Side-by-Side Co-Development

Add a **gitignored** `pokers-hidden/.cargo/config.toml` while editing both repositories simultaneously:

```toml
[patch."https://github.com/winderdoot/pokers.git"]
poker-engine = { path = "../pokers/crates/poker-engine" }
poker-bots   = { path = "../pokers/crates/poker-bots" }
poker-app    = { path = "../pokers/crates/poker-app" }
```

Once changes in `pokers` are pushed, bump `rev` in `pokers-hidden/Cargo.toml`.

---

## 4. Running Private Bots Inside the Simulation Lab GUI

`poker-app` is structured as both a library and a thin binary. In `pokers-hidden/crates/hidden-bots`, expose a factory list (optionally gated behind an `app-hook` feature so headless/submission builds never pull in `poker-app` or Slint):

```rust
use poker_app::ExternalBotFactory;

pub fn factories() -> Vec<ExternalBotFactory> {
    vec![ExternalBotFactory {
        id: "my-bot",
        name: "My Bot",
        description: "Private candidate bot",
        build: || Box::new(MyBot::new()),
    }]
}
```

Then in `pokers-hidden/crates/hidden-app/src/main.rs`:

```rust
fn main() -> Result<(), slint::PlatformError> {
    poker_app::run_app(hidden_bots::factories())
}
```

Running `cargo run --release -p hidden-app` opens the exact same desktop app and **Simulation Lab**, with your private bots listed first with an `EXTERNAL` badge and pre-selected as the default candidate against the built-in `Core 5` and `Extended 4` baselines.

---

## 5. Isolating Untrusted Third-Party SDKs

- Keep any external competition SDK adapter (e.g., WebSocket harness or CLI validator) in its own standalone directory with its own `Cargo.toml` and `Cargo.lock`, **excluded** from Cargo workspace `members`.
- Run untrusted SDK builds, conformance checks, and latency/memory benchmarks inside resource-limited Docker containers (`--network=none`, explicit `--cpus` and `--memory` caps, non-root user, read-only root filesystem, no secrets mounted).
- Never depend on `poker-app`, Slint, or `poker-bots`'s `llm` feature inside a competition submission binary.
