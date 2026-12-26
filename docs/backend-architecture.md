# Backend Architecture & Requirements (`crates/poker-engine`)

Rough requirements and architecture for the pure-Rust poker engine in `crates/poker-engine`. The design prioritizes **modularity**, **simplicity**, **determinism**, and **complete independence from the Slint frontend**, while organizing the code from day one so additional community-card poker variants can be added without refactoring the core.

---

## 1. Design Principles

1. **UI- & I/O-independent**: `poker-engine` never depends on Slint, async runtimes, networking, or filesystem I/O. It is a pure-Rust library with minimal dependencies (`rand` only initially; no `serde` or HTTP clients).
2. **Synchronous step-driven state machine**: The engine does not own an event loop or block waiting on players. Callers drive the table by advancing hands and submitting `PlayerAction`s. This single API serves:
   - **Slint desktop UI** (hot-seat humans, timed built-in bots, and background-thread LLM bots).
   - **Headless simulations** (tight native-speed loops over thousands of tournaments).
3. **Variant-ready without over-engineering**: Target **community-card poker variants** (Texas Hold'em first; Omaha / PLO, Short Deck, etc. later). Keep shared betting, pot, and seat mechanics generic, and isolate variant-specific rules behind a small `Variant` trait.
4. **Information hiding by construction**: Bots and UI views receive a sanitized `PlayerView` that never exposes opponents' unrevealed hole cards.
5. **Deterministic & testable**: All randomness (deck shuffling, tie-breaks if any) uses an injectable `Rng` (`rand::Rng`) so any hand or tournament can be replayed from a seed.
6. **Integer chips only**: All stacks, bets, blinds, and pots use `u64` (never floating-point numbers).

---

## 2. Functional Requirements

### 2.1 Initial Milestone: No-Limit Texas Hold'em Sit-and-Go

- **Seats**: 2 to 9 players per table.
- **Tournament / Sit-and-Go lifecycle**:
  - All players start with a configurable starting stack.
  - Optional blind-level schedule (e.g., blinds/antes increase every *N* hands; fixed blinds when only one level is configured).
  - Players with `0` chips at the end of a hand are marked **eliminated** (with finishing placement recorded).
  - Table finishes when only one player retains chips (winner declared).
  - *Note*: Hand execution is kept decoupled from tournament lifecycle so Cash Game mode (rebuys, top-ups, sit-out/sit-in) can be layered on later without touching hand rules.
- **Texas Hold'em rules**:
  - Standard 52-card deck, 2 private hole cards per active player.
  - Streets: `Preflop` (0 board) → `Flop` (3 board) → `Turn` (1 board) → `River` (1 board) → `Showdown`.
  - Standard dealer button rotation, including **heads-up (2-player) rules** (button posts Small Blind, acts first preflop and last postflop).
  - No-Limit betting: `Fold`, `Check`, `Call`, `Bet(amount)`, `Raise(to_amount)` (with all-in handling for short stacks, minimum raise sizing, and proper action re-opening rules when a short all-in does not meet a full raise).
  - **Main pot and side pots**: Exact side-pot construction for multi-way all-ins, split pots on ties, and deterministic odd-chip distribution (first active seat clockwise from the dealer button).
  - **Showdown & early termination**: Hand ends immediately when all but one player fold (no showdown required); when all remaining active players are all-in, remaining board streets are dealt automatically to showdown.

### 2.2 Future Variant Extensibility

The architecture must accommodate future community-card variants with zero changes to pot math, seat rotation, or the state machine loop:

| Variant | Deck | Hole Cards | Betting Limit | Hand Evaluation |
| :--- | :--- | :--- | :--- | :--- |
| **Texas Hold'em** *(v1)* | 52 cards | 2 | No-Limit *(later Fixed/Pot)* | Best 5 of (2 hole + 5 board) |
| **Omaha (PLO / PLO5)** | 52 cards | 4 *(or 5)* | Pot-Limit | Exact 2 hole + 3 board |
| **Short Deck (6+)** | 36 cards (6–A) | 2 | No-Limit + button/all antes | Best 5 of 7; Flush > Full House; A-6-7-8-9 straight |

---

## 3. Directory & Module Layout

```text
crates/poker-engine/src/
├── lib.rs                 # Public API re-exports
├── cards.rs               # Suit, Rank, Card, Deck (with injectable Rng shuffle)
├── eval.rs                # Pure-Rust 5-card hand evaluator & HandRank
├── rules/                 # Variant abstraction & betting/forced-bet configs
│   ├── mod.rs             # Variant trait, Street, BettingLimit, ForcedBets
│   └── holdem.rs          # TexasHoldem implementation (future: omaha.rs, short_deck.rs)
├── state/                 # Core state machine & data types
│   ├── mod.rs
│   ├── action.rs          # PlayerAction, LegalActions, ActionError
│   ├── event.rs           # GameEvent enum (transition log for UI, hand log, stats)
│   ├── pot.rs             # Main pot & side-pot calculator + payout resolution
│   ├── hand.rs            # Single-hand state machine (streets, betting rounds, showdown)
│   ├── table.rs           # Multi-hand Sit-and-Go table (button, blinds, eliminations)
│   └── view.rs            # Sanitized PlayerView & PublicSeatView (information hiding)
├── bot/
│   └── mod.rs             # Lightweight sync Bot trait (+ on_new_match, decide_with_budget)
├── stats.rs               # Event-driven HUD stats (VPIP/PFR/AF/WTSD/W$SD) & latency percentiles
└── sim.rs                 # Headless Sit-and-Go & duplicate-deal HU runners (separated RNG)
```

> **Boundary rule**: All concrete bots, both heuristic and LLM/HTTP, live **outside** `poker-engine` in `crates/poker-bots` (see [bots-architecture.md](bots-architecture.md)). They interact with `poker-engine` through the exact same `PlayerView` → `PlayerAction` boundary as human players.

---

## 4. Core Abstractions

### 4.1 Cards & Hand Evaluation (`cards.rs`, `eval.rs`)

- **`Card`**: Compact value type (`Rank` × `Suit`), `Copy + Eq + Hash + Ord`.
- **`Deck`**: Constructed from a slice/iterator of cards (allowing 52-card or 36-card decks) and shuffled via `deck.shuffle(&mut rng)`.
- **`HandRank`**: A single comparable value (`Ord + Eq`) packing hand category (High Card through Straight Flush) and tiebreaker kickers, plus a human-readable category enum for UI display.
- **Evaluator composition**:
  - `eval.rs` provides a clean, zero-dependency pure-Rust 5-card evaluator (`evaluate_5(cards: [Card; 5]) -> HandRank`, plus a Short Deck variant helper when needed).
  - Each `Variant` composes this 5-card evaluator over its legal combinations:
    - Hold'em: max over $\binom{7}{5} = 21$ combinations.
    - Omaha: max over $\binom{4}{2} \times \binom{5}{3} = 60$ combinations.
  - Because callers only depend on `Variant::evaluate_hand(&self, hole: &[Card], board: &[Card]) -> HandRank`, the internal 5-card evaluator can later be swapped for a lookup-table implementation for higher simulation speed with zero API changes.

### 4.2 Variant & Betting Configuration (`rules/`)

```rust
pub enum BettingLimit {
    NoLimit,
    PotLimit,
    FixedLimit { small_bet: u64, big_bet: u64 },
}

pub struct ForcedBets {
    pub small_blind: u64,
    pub big_blind: u64,
    pub ante: u64, // 0 when no ante
}

pub trait Variant: Send + Sync {
    fn name(&self) -> &'static str;
    fn build_deck(&self) -> Deck;
    fn hole_card_count(&self) -> usize;
    fn board_cards_for_street(&self, street: Street) -> usize;
    fn betting_limit(&self) -> BettingLimit;
    fn evaluate_hand(&self, hole: &[Card], board: &[Card]) -> HandRank;
}
```

- **v1 scope**: `NoLimit` validation is implemented first; `PotLimit` and `FixedLimit` variants exist in `BettingLimit` (or are cleanly structured for immediate extension) so PLO and Limit Hold'em plug in without changing `TableConfig` or `HandState`.
- **Table configuration**: `TableConfig` holds the chosen `Variant`, starting stack, seat list, and `BlindSchedule` (a list of `BlindLevel { hands_per_level: Option<u32>, forced_bets: ForcedBets }`).

---

## 5. Step-Driven State Machine (`state/`)

### 5.1 Separation of Table vs. Hand

- **`Table<V: Variant>`** owns multi-hand tournament state:
  - `seats: Vec<Seat>` (seat ID, player name, stack, status: `Active` / `Eliminated`, finish place).
  - `dealer_idx: usize`, `hand_number: u64`, `blind_schedule`.
  - `current_hand: Option<HandState>` (present while a hand is in progress).
- **`HandState`** owns single-hand state:
  - Shuffled `Deck`, `street: Street`, `board: Vec<Card>`.
  - Per-seat hand state (hole cards, committed chips this street, total committed this hand, folded/all-in flags, `acted_this_street`).
  - Current bet to match, `last_full_raise` (for min-raise enforcement), and `acting_seat: Option<SeatId>`.

### 5.2 Execution Flow

The caller advances the engine through explicit, synchronous calls that each return `Result<Vec<GameEvent>, EngineError>`:

1. **`table.start_hand(&mut rng)`**
   - Verifies at least 2 non-eliminated players remain (otherwise marks tournament finished).
   - Advances dealer button and blind level if due.
   - Posts blinds/antes (handling short-stack all-ins automatically).
   - Deals `variant.hole_card_count()` cards to each active seat.
   - Sets `acting_seat` to the first player to act preflop.
   - Returns `Vec<GameEvent>` (`HandStarted`, `BlindsPosted`, `HoleCardsDealt`, `TurnStarted`, etc.).
2. **Decision loop** (while `table.phase() == TablePhase::AwaitingAction(seat_id)`):
   - Caller requests `let view = table.player_view(seat_id)` (includes `view.legal_actions`).
   - Caller obtains a `PlayerAction` from:
     - Slint UI controls (human player),
     - `bot.decide(&view, &mut rng)` (built-in sync bot), or
     - A background async LLM worker (converted into `PlayerAction`).
   - Caller submits `table.apply_action(seat_id, action)`.
   - Engine validates the action against `LegalActions`, updates stacks/bets, and automatically advances through:
     - Next player's turn, OR
     - Next street (dealing community cards and resetting street bets), OR
     - Runout to showdown (when ≤1 non-all-in players can still act), OR
     - Hand resolution (evaluating hands, resolving main + side pots, awarding chips, eliminating 0-chip seats, checking for tournament winner).
   - Returns all `GameEvent`s produced by that step in chronological order.

### 5.3 Betting & Pot Edge Cases

- **Legal actions & bounds**: `LegalActions` explicitly computes `can_fold`, `can_check`, `call_amount: Option<u64>`, and `bet_or_raise: Option<BetRange { min, max }>`. Both the UI bet slider and bot validation rely on this single source of truth.
- **Short all-in raise rule**: If a player goes all-in for less than a full minimum raise, it raises the amount to call for others, but does **not** re-open raising for players who have already acted on the current street.
- **Side pots (`pot.rs`)**: Computed purely from each player's total contribution in the hand and whether they folded. Side pots are awarded from top-most or main-first to the highest `HandRank` among eligible non-folded seats, splitting ties evenly with any odd chip(s) awarded clockwise starting left of the dealer button.

---

## 6. Dual Read API: Events & Sanitized Views

### 6.1 `GameEvent` Stream (`state/event.rs`)

Every state transition emits structured, self-contained events:
- `HandStarted { hand_number, dealer, blinds }`
- `BlindPosted { seat, amount, kind }` (SmallBlind / BigBlind / Ante)
- `HoleCardsDealt { seat, count }` *(cards omitted from public event stream to prevent leaks)*
- `ActionTaken { seat, action, chips_committed, is_all_in }`
- `StreetDealt { street, cards }`
- `ShowdownRevealed { seat, hole_cards, hand_rank }`
- `PotAwarded { pot_index, amount, winners }`
- `PlayerEliminated { seat, finish_place }`
- `HandEnded { hand_number }`
- `TournamentEnded { winner }`

Consumers use these events without digging into engine internals:
- **Slint UI**: Triggers card deal/flip animations, updates seat badges, and appends entries to the Hand Log modal.
- **Future Stats Collector**: Subscribes to the event stream to compute VPIP, PFR, 3-bet%, WTSD, BB/100, and tournament ROI cleanly outside the core rules.

### 6.2 `PlayerView` (`state/view.rs`)

`table.player_view(seat_id)` builds a snapshot safe to hand to any bot or hot-seat screen:
- Viewer's `seat_id`, `hole_cards`, and `legal_actions` (if it is their turn).
- Current `street`, `board`, `pots`, `dealer`, `acting_seat`, and `blinds`.
- Public per-seat info (`PublicSeatView`: seat ID, name, stack, current street bet, status, revealed cards only at showdown).
- Current hand's public action history (useful for bots and LLM prompts).

---

## 7. Bots & Headless Simulation (`bot/`, `sim.rs`)

### 7.1 `Bot` Trait

```rust
pub trait Bot: Send {
    fn name(&self) -> &str;
    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction;

    /// Called before each new match/mirror-match so stateful bots reset cleanly.
    fn on_new_match(&mut self) {}

    /// Optional time-budgeted decision hook for anytime/search bots.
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

- Synchronous and deterministic (seeded RNG passed in).
- `poker-engine::Bot` + `PlayerView` serve as the **single canonical interface** for local play, headless simulations, and external/private bots (no local adapter layer required; see [external-bots-guide.md](external-bots-guide.md)).
- Basic bots in `crates/poker-bots/src/basic.rs` and archetypes in `crates/poker-bots/src/archetypes.rs` are cataloged via `BotKind` (5 core baselines + 4 extended sparring partners).

### 7.2 Headless & Duplicate-Deal Runners (`sim.rs`, `stats.rs`)

- Runs Sit-and-Go tournaments (`run_tournament`, `run_batch`) with **strictly separated** deck RNG and per-seat bot RNG so varying bot RNG usage never shifts card deals.
- Supports deterministic deck injection (`HandState::start_with_deck`, `Table::start_hand_with_deck`, `generate_decks`) and a clamped `BlindSchedule::heads_up_100bb_20h()` preset (100 BB / 20 hands per level, `50/100` → `200/400`, no ante).
- Provides duplicate-deal Heads-Up runners (`run_duplicate_pair`, `run_duplicate_match`, `run_duplicate_hands`, `run_duplicate_gauntlet`, `run_round_robin`) with seat-swapping, cancellation (`&AtomicBool`), progress callbacks, optional `DecisionTimeoutPolicy`, and event-driven HUD/latency metrics (`HandStatsTracker`, `HudStats`, `LatencySummary`).

---

## 8. Suggested Implementation Milestones

1. **Milestone 1 — Cards & Evaluator**: `cards.rs`, `eval.rs`, and exhaustive unit tests for all hand categories, tiebreakers, and wheel straights (A-2-3-4-5).
2. **Milestone 2 — Pot & Variant Rules**: `state/pot.rs` (main/side pots, split pots, odd chips) and `rules/holdem.rs` (`Variant` trait + `TexasHoldem`).
3. **Milestone 3 — Hand & Table State Machine**: `state/hand.rs`, `state/table.rs`, `state/view.rs`, `state/event.rs` with deterministic unit tests covering heads-up blinds, short all-ins, multi-way side pots, and tournament eliminations.
4. **Milestone 4 — Basic Bots & Headless Sim**: `bot/` and `sim.rs`, verified by running thousands of seeded bot-only tournaments with chip-conservation invariants (`sum(stacks) == total_starting_chips` after every hand).
5. **Milestone 5 — Frontend Integration**: Wire `crates/poker-app`'s `ActiveTableController` to `poker-engine`'s `Table` and `GameEvent` stream.
