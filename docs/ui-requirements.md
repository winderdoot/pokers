# Rough UI Requirements (Initial Prototype)

> **Status:** historical. The prototype described here has been built, and the app now runs on the real `poker-engine`. For the current design, see [frontend-architecture.md](frontend-architecture.md).

This document captures the initial UI requirements for the desktop poker table simulator built in **Slint** (Royalty-Free license). Simulation & analytics views are intentionally deferred for now; the immediate goal is an interactive UI shell and an active table view suitable for experimenting with Slint layouts and card animations.

---

## 1. Visual Style & Theme

- **Overall Aesthetic**: Modern dark dashboard chrome paired with a rich emerald/forest-green felt oval poker table.
- **Playing Cards**: Pure Slint custom-drawn cards — crisp white rounded rectangles with **four-color suits** (spades: black/charcoal, hearts: red, diamonds: blue, clubs: green) and a patterned card back.
- **Animations**: Smooth Slint property animations for card hover/lift, flip-to-reveal, and dealing/movement experiments.
- **Window**: Resizable desktop window (default ~1280×800).

---

## 2. Screen Flow & Navigation

Top-level navigation uses a **Launcher / Home screen** that opens dedicated views:

1. **Launcher / Home Screen**
   - Clean dark landing screen with mode cards/buttons:
     - **Play a Table** → opens the Interactive Table Setup view.
     - **Run Simulation** → *(deferred; shown as disabled/coming-soon placeholder for now)*.
2. **Interactive Table Setup View** → transitions into **Active Table View** when starting a session (and allows returning to the Launcher).
3. **Active Table View** → top bar includes a **Back / Exit** button and a **Hand Log** modal trigger.

---

## 3. Interactive Table Setup View

Instead of a static modal dialog, table setup happens **directly on the poker table**:

- **Live Table Canvas**: The oval felt table is already displayed in front of the user.
- **Dynamic Seats (2 to 9 max)**:
  - Starts with **2 filled seats** by default.
  - Empty/unassigned seats are displayed around the table as visual highlights/slots.
  - A button on/near the table (**+ Add Seat**) adds a new seat and **automatically repositions all seats evenly around the oval** (up to 9 seats max). Removing a seat similarly repositions remaining seats.
- **Per-Seat Configuration Popover**:
  - Clicking any seat opens a **compact popover/card right next to that seat** to configure:
    - Player type: **Local Player** (multiple local players supported for hot-seat play) or a specific **Bot** type (e.g., Built-in Tight/Aggressive/Random bots, LLM Bot).
    - Player/Bot display name.
    - Remove seat action (when > 2 seats).
- **Future Extensibility**: Leave clean space (e.g., top/bottom bar or expandable drawer) for future table-level settings such as blinds, starting stacks, and ante rules.
- **Start Table Action**: Enabled once all placed seats are assigned; transitions into the Active Table View carrying over the configured seats.

---

## 4. Active Table View

Designed to keep the table surface clean and uncluttered:

### Table Surface
- **Oval Felt Table**: Displays the configured seats positioned evenly around the perimeter.
- **Seat Badges**: Compact cards per seat showing player name, role/bot tag, chip stack, dealer button (`D`), and status badges (e.g., `"Thinking..."` for bots/LLMs, or last action like `"Raise 60"`, `"Check"`, `"Fold"`).
- **Center Area**: Community cards (up to 5) and pot display.

### Bottom-Middle: Interactive Player Hand
- Displays the active local player's hand as **two fanned-out hidden cards** (face-down by default, naturally supporting multi-player hot-seat privacy).
- **Hover Interaction**: Hovering over the cards causes them to grow slightly, and the specifically hovered card raises up slightly.
- **Click Interaction**: Clicking flips the cards to reveal their faces; clicking again hides them face-down.

### Bottom-Right: Action Panel
- Compact betting/action panel containing:
  - **Fold**
  - **Check / Call**
  - **Bet / Raise** button paired with a **bet slider** and quick-bet presets (e.g., `1/2 Pot`, `Pot`, `All-In`).

### Top Bar & Log Modal
- Minimal top bar with navigation back to setup/launcher and a **Hand Log** button that opens a modal overlay for viewing the hand action log (and future LLM bot reasoning).

---

## 5. Initial Prototype Scope

For the first Slint prototype:
- No real poker engine or game loop runs yet (mock chip stacks, mock community cards, mock log entries).
- Full interactive navigation: **Launcher → Interactive Table Setup → Active Table**.
- Active Table includes sandbox controls (e.g., deal/reset/flip triggers) as needed to experiment with Slint card animations.
