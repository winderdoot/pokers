# Bots & LLM Integration Architecture (`crates/poker-bots`)

Architecture decisions and implementation guidelines for built-in heuristic poker bots and OpenRouter LLM opponents.

---

## 1. Crate Boundary Decision

- **`crates/poker-engine`** owns only the `Bot` trait (`fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction`), keeping the core engine `rand`-only and completely free of HTTP, TLS, or serialization dependencies.
- **`crates/poker-bots`** owns all concrete bot implementations — both pure-Rust heuristic archetypes and the OpenRouter LLM client — so both `crates/poker-app` and future headless CLI simulation runners can share them without depending on Slint.
- **Information hiding by construction**: Every bot (heuristic or LLM) receives only a sanitized `PlayerView`. Opponents' unrevealed hole cards are never present in `PlayerView` and therefore cannot leak into prompts or heuristics.

---

## 2. Heuristic Bot Guidelines

- **Deterministic & fast**: All built-in bots (`basic.rs`, `archetypes.rs`, `helpers.rs`) must use only the caller-provided `&mut dyn RngCore` and never perform I/O or wall-clock calls, ensuring reproducible seeded tournaments.
- **Guaranteed legal actions**: Bots must read `view.legal_actions` and clamp bet/raise sizes into `[min, max]` via shared helpers (`choose_bet_or_raise`, `choose_all_in`, `check_or_fold`, `check_or_call`).
- **Stateful bots**: Because `Bot::decide` takes `&mut self`, bots may track per-session state (e.g., `TiltBot` tracking chip deltas across hands) as long as they remain deterministic for a given sequence of views and RNG seed.
- **Frontend presentation**: Every bot archetype should expose a short, recognizable UI name and a 1-line playstyle description in `poker-app`'s Table Setup popover.

---

## 3. OpenRouter LLM Integration Guidelines

### 3.1 Secrets & Runtime `.env` Loading (`env_config.rs`)
- API keys are **never committed** to the repository (`.env` and `.env.local` are gitignored).
- Keys are loaded at runtime from a user-configurable local `.env` file path (default `.env`) and variable name (default `OPENROUTER_API_KEY`), falling back to process environment variables if not present in the file.
- Both the file path and key name are editable live in the desktop app's **Options → Configure .env** dialog; the raw secret is never rendered in the UI or logged.

### 3.2 Model Selection & Extensibility (`catalog.rs`)
- **`openrouter/free`** is the default zero-maintenance auto-router (resilient when individual free endpoints rotate).
- Live `:free` models are discovered via OpenRouter's public `GET /api/v1/models` endpoint (no API key required) and sorted to prioritize **Small / Fast** and **Medium** models suitable for interactive table pacing.
- The model field also accepts any arbitrary OpenRouter model ID so inexpensive paid models can be used without code changes.

### 3.3 Prompting, Streaming Thoughts & Defensive Parsing (`prompt.rs`, `parser.rs`, `openrouter.rs`)
- Requests use `ureq` on a dedicated background `std::thread` (no `tokio` runtime required) with `stream: true` (SSE) so partial `"thought"` text streams live into the UI's interactive thinking box.
- Prompts instruct models to emit compact JSON with `"thought"` first, followed by `"action"` and `"amount"`.
- Parsing is strictly defensive: `<think>...</think>` blocks and markdown code fences are stripped, bet/raise amounts are clamped to `LegalActions`, and illegal actions are coerced safely.
- **Never stall the table**: On missing API key, HTTP `429` rate limit, timeout, or unparseable output, the client automatically falls back to `TightAggressiveBot` and records a concise warning in the Hand Log.

### 3.4 Non-Blocking UI Wiring (`poker-app`)
- `ActiveTableState` tracks a monotonic `turn_generation` counter. Background LLM threads send streamed thought updates and the final `LlmDecision` over an `mpsc` channel polled by a lightweight Slint timer; stale responses (e.g., if the user starts a new hand or exits the table) are discarded cleanly.
- **Show LLM Thoughts** is toggleable live mid-game in **Options**, controlling both the interactive table thinking box and Hand Log thought entries.
