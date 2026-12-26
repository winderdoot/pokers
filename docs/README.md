# Documentation

This folder holds project requirements, architecture decisions, and design specifications for the poker table simulator.

## Documents
- [ui-requirements.md](ui-requirements.md) — Rough UI requirements for the initial Slint prototype (Launcher, Interactive Table Setup, Active Table, and card interactions).
- [frontend-architecture.md](frontend-architecture.md) — Rust code organization guidelines for `crates/poker-app` (composition root, per-screen controllers, and shared UI models).
- [backend-architecture.md](backend-architecture.md) — Requirements, module layout, state machine design, and variant extensibility for `crates/poker-engine`.
- [bots-architecture.md](bots-architecture.md) — Architecture decisions and guidelines for `crates/poker-bots` (heuristic bot archetypes and OpenRouter LLM integration).
- [external-bots-guide.md](external-bots-guide.md) — Two-repository workflow (`pokers` + private `pokers-hidden`) and `ExternalBotFactory` plug-in guide for the Simulation Lab GUI.
- [phases/](phases/) — Checklists for repository work, one file per phase.

## Planned
- Headless simulation metrics & plotting requirements
