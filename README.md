# Poker Table Simulator

A **pure-Rust** No-Limit Texas Hold'em desktop poker table simulator built with [Slint](https://slint.dev/), featuring 9 deterministic heuristic poker bots, live streaming **OpenRouter LLM** opponents with an interactive Thought Inspector, custom card/shuffle/showdown animations, and a built-in sample-based audio mixer.

---

## Features

- **Interactive Sit-and-Go Tables (2–9 Seats)**: Mix local hot-seat human players, built-in heuristic bots, and OpenRouter LLM bots around an emerald-felt table.
- **9 Built-in Heuristic Bot Archetypes**: Distinct, deterministic playstyles (from ultra-tight Nits and slow-playing Trappers to Monte Carlo Equity Sharks and stateful Tilt Gamblers).
- **OpenRouter LLM Opponents**:
  - Supports `openrouter/free` (automatic free router), live `:free` small/medium model discovery with automatic failover, ultra-cheap `Budget (~$)` models, and custom model IDs.
  - Streams live thoughts into a scrollable table widget and an expandable **LLM Thought Inspector** (which pauses bot turns while you read the full chain-of-thought and turn history).
- **Polished Table Presentation**:
  - Four selectable deck shuffle animations (*Riffle*, *Cut*, *Wash*, *Grand*), flying board reveals, multi-pot/side-pot inspection, and two-tier showdown highlights separating the core made hand from kicker tiebreakers.
  - Configurable **Showdown Pacing** (*Auto* or *Step-by-Step*), **Sound Effects Volume**, and proportional **UI Scale** (`80%–130%`).
- **Clean Pure-Rust Workspace**: Decoupled `poker-engine` (zero I/O, seedable RNG), `poker-bots` (heuristics + OpenRouter client), and `poker-app` (Slint desktop UI).

---

## Prerequisites

1. **Rust Toolchain** (Rust 1.96 or newer, 2024 edition):
   - Install via [rustup.rs](https://rustup.rs/).
2. **Platform Build Tools**:
   - **Windows**: Visual Studio Build Tools with *Desktop development with C++* (MSVC linker).
   - **Linux**: Standard C compiler and audio/GUI dev packages (e.g., `libasound2-dev`, `pkg-config`, `libxkbcommon-dev`, `libfontconfig1-dev`).
   - **macOS**: Xcode Command Line Tools (`xcode-select --install`).
3. **Optional — OpenRouter API Key** (only needed if you seat an **LLM Bot**):
   - Get a free key at [openrouter.ai](https://openrouter.ai/). Without a key, LLM seats automatically fall back to a local bot so tables never stall.

---

## Quick Start

```bash
git clone https://github.com/winderdoot/pokers.git
cd pokers
cargo run -p poker-app
```

For faster runtime performance (recommended for smooth 60 FPS animations):

```bash
cargo run --release -p poker-app
```

---

## Setting Up OpenRouter LLM Bots (Optional)

1. Create a local `.env` file in the repository root (already gitignored — **never commit your key**):
   ```env
   OPENROUTER_API_KEY=sk-or-v1-your-key-here
   ```
2. Launch the app and open **Options → Configure .env** if you want to point to a different `.env` file path or variable name at runtime.
3. In **Table Setup**, click any seat → choose **LLM Bot** → pick `openrouter/free`, a live `:free` model, a `Budget (~$)` model, or paste any OpenRouter model slug, and select a playstyle persona (*Balanced*, *Shark*, *Rock*, or *Chaos*).
4. During play, toggle **Show Thoughts** anytime (even mid-game) in **Options**, or click **Expand** on the thinking box to pause bots and inspect the full chain-of-thought across recent turns.

---

## Built-in Bot Archetypes

| Bot | Playstyle |
| :--- | :--- |
| **Tight Bot** | Selective starting hands, strong value bets |
| **Maniac Bot** | Loose-aggressive; relentless raises & scary-board bluffs |
| **Station Bot** | Passive caller; rarely folds once in a pot |
| **Random Bot** | Unpredictable wildcard across all legal actions |
| **Nit Bot** | Ultra-tight rock; waits patiently for premium holdings |
| **Trapper Bot** | Slow-plays monsters on early streets, springs Turn/River check-raises |
| **Shark Bot** | Seeded Monte Carlo pot-odds & position player |
| **Shover Bot** | Disciplined deep-stacked, tournament all-in push/fold when short (≤12 BB) |
| **Tilt Bot** | Starts calm, but big pot losses spike its tilt meter into reckless play |

---

## Workspace Structure & Verification

```text
crates/
├── poker-engine/   # Pure-Rust rules, 5-card evaluator, table state machine, Bot trait, headless sim
├── poker-bots/     # 9 heuristic bots + OpenRouter streaming client, .env loader & model catalog
└── poker-app/      # Slint desktop frontend, animations, audio mixer & prepared assets
docs/               # Architecture decisions and requirements
```

Headless bot-only simulation is currently a library API only (`run_tournament` and `run_batch` in `poker-engine`). It has no UI or command-line runner yet.

Run tests and linter across the entire workspace:

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

---

## License

The source code is licensed under the [Apache License 2.0](LICENSE). The UI framework and audio assets keep their own licenses, listed below.

## Third-Party Attribution

### UI Framework
Built with **[Slint](https://slint.dev/)** under the Slint Royalty-Free License (see the `AboutSlint` badge on the Launcher screen).

### Audio Assets
All prepared audio clips in `crates/poker-app/assets/` are sourced from the following creators:

- **Casino Audio Pack** by [Kenney](https://kenney.nl/assets/casino-audio) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
- **"Jazzy_Guitar_Dm_85bpm"** by [malusmonsta](https://freesound.org/s/865597/) — Licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) *(sliced into short showdown phrases)*
- **"Jazz Chords Gm approximately"** by [nicpressley](https://freesound.org/s/770969/) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
- **"Minimal UI pack – pops clicks ticks.wav"** by [DesignDean](https://freesound.org/s/538236/) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
- **"wind chimes - single 04.wav"** by [Anthousai](https://freesound.org/s/398496/) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
- **"pleasant_UI_trill"** by [harrisonlace](https://freesound.org/s/753819/) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
- **"Chime-Improper.flac"** by [drooler](https://freesound.org/s/660863/) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
- **"Knocking on Wood"** by [ominouswhoosh](https://freesound.org/s/679772/) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
- **"cards.wav"** by [atahankahraman](https://freesound.org/s/678815/) — Licensed under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
