# Frontend Rust Architecture (`crates/poker-app`)

Guidelines for organizing Rust code in the Slint desktop frontend (`crates/poker-app`). These rules keep UI state modular, easy to navigate, and unit-testable as the app grows from prototype mocks to full `poker-engine` integration.

---

## Directory Layout

```text
crates/poker-app/src/
├── lib.rs                     # Exposes ExternalBotFactory & run_app(extra_bots)
├── main.rs                    # 3-line public binary calling poker_app::run_app(vec![])
├── animations/                # Shared CardAnimation catalog & StageTimeline
│   ├── mod.rs                 # CardAnimation trait, catalog(), easing helpers
│   ├── timeline.rs            # Generic StageTimeline<T> for multi-stage UI sequences
│   ├── riffle_shuffle.rs      # RiffleShuffleAnimation (default shuffle)
│   ├── quick_cut.rs           # QuickCutAnimation
│   ├── casino_wash.rs         # CasinoWashAnimation
│   └── grand_shuffle.rs       # GrandShuffleAnimation
├── audio/                     # Sound engine: cue config, asset decoding, mixer
├── models/                    # Shared UI state, enums, and Slint adapters
│   ├── mod.rs
│   ├── card.rs                # CardData helpers & deck builders
│   ├── options.rs             # GameOptions (PayoutPacing, ShuffleStyle, BotThinkDelay)
│   └── seat.rs                # SeatRole, SeatState, SeatRoster & oval layout math
└── screens/                   # One controller module per screen with Rust logic
    ├── mod.rs
    ├── table_setup.rs         # Mirrors ui/table_setup.slint
    ├── active_table/          # Active Table controller, deal intro, showdown, payouts
    ├── simulation.rs          # Mirrors ui/simulation.slint (duplicate-deal Lab & worker thread)
    ├── animation_viewer.rs    # Mirrors ui/animation_viewer.slint
    └── deck_viewer.rs         # Mirrors ui/deck_viewer.slint
```

---

## Core Guidelines

### 1. Keep `main.rs` a Thin Composition Root
- `main.rs` only declares top-level modules (`mod models; mod screens;`), invokes `slint::include_modules!()`, creates `AppWindow`, constructs shared state and screen controllers, calls each controller's `bind(&ui)`, and runs `ui.run()`.
- Never add business logic, helper functions, or inline callback closures to `main.rs`.

### 2. Isolate Each Screen in `src/screens/`
- Mirror the `.slint` screen structure: a screen `ui/<name>.slint` that owns Rust state or handles callbacks gets a matching `src/screens/<name>.rs`.
- Purely declarative screens (like `ui/launcher.slint`, which only switches `current-screen` in `app.slint`) do not need an empty Rust file until they acquire Rust state or callbacks.
- Each screen module exposes a **Controller struct** (e.g., `TableSetupController`, `ActiveTableController`, `DeckViewerController`):
  - **Pure state methods (`&mut self`)**: Put state transitions on the struct (or a dedicated `<Screen>State` struct) without depending on `AppWindow` so they can be unit-tested directly with `cargo test`.
  - **Single `bind(self, ui: &AppWindow)` method**: Pushes initial state to Slint and wires only that screen's callbacks to controller methods.
- **Scaling a screen**: Once a screen file exceeds ~250–300 lines, promote `screens/<name>.rs` to a directory module `screens/<name>/mod.rs` with focused submodules.

### 3. Encapsulate Shared State & Boundary Types in `src/models/`
- **Group related state into structs**: Instead of passing loose `Rc<RefCell<Vec<...>>>` and `Rc<RefCell<i32>>` locals across screens, bundle them into a cohesive struct (e.g., `SeatRoster` owns both `seats` and `next_id`, plus layout and validation logic).
- **Avoid stringly-typed Rust logic**: Convert Slint strings (like `"bot-tight"`) into Rust enums (`SeatRole`) at the Slint callback boundary.
- **Keep `poker-engine` decoupled**: `models/` contains UI-layer state and adapters that convert into Slint-generated structs (`SeatData`, `CardData`). Game rules and hand evaluation stay in `crates/poker-engine`.

### 4. Slint Callback & Ownership Conventions
- Always capture `ui.as_weak()` (never a strong `AppWindow` handle) inside Slint callbacks to prevent reference cycles.
- Keep `Rc<RefCell<...>>` handles scoped inside the controller that owns them (or passed explicitly into `Controller::new(...)` when shared across screens, such as `SeatRoster`).
- When a screen updates individual items in a Slint list in-place (like flipping one card in `DeckViewerController`), hold an `Rc<VecModel<T>>` and use `set_row_data` instead of rebuilding the entire model.

### 5. Keep Animation Viewer & Active Table Shuffles Synced (Single Source of Truth)
- Every deck shuffle animation must implement `CardAnimation` in `crates/poker-app/src/animations/` and be registered in `animations::catalog()`.
- Both the **Animation Viewer** (`screens/animation_viewer.rs`) and the **Active Table** (`screens/active_table/deal_intro.rs`) must consume the exact same `CardAnimation` implementations—never duplicate shuffle choreography in Slint or screen controllers. Only card/position scale and table anchor offset should differ between the two views.
- Whenever a new shuffle animation is added to `animations::catalog()`, expose it in `ShuffleStyle` (`models/options.rs`), `OptionsModal` (`ui/options_modal.slint`), and `DealIntroSequencer` so both screens stay in sync.
