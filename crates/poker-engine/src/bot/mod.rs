//! Synchronous, deterministic bot interface.
//!
//! Concrete bot implementations (both pure-Rust heuristic archetypes and LLM/HTTP
//! bots) live in the dedicated `crates/poker-bots` workspace crate so `poker-engine`
//! stays minimal and I/O-free.

use std::time::Duration;

use rand::RngCore;

use crate::state::{PlayerAction, PlayerView};

/// A synchronous poker bot that chooses a [`PlayerAction`] from a sanitized [`PlayerView`].
pub trait Bot: Send {
    /// Display name for this bot.
    fn name(&self) -> &str;

    /// Chooses a legal action given the bot's sanitized view of the table and an injectable RNG.
    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction;

    /// Called before each new match or mirror-match so stateful bots can reset cleanly.
    fn on_new_match(&mut self) {}

    /// Optional time-budgeted decision hook for anytime/search bots.
    ///
    /// Defaults to ignoring `budget` and delegating to [`Self::decide`].
    fn decide_with_budget(
        &mut self,
        view: &PlayerView,
        rng: &mut dyn RngCore,
        _budget: Option<Duration>,
    ) -> PlayerAction {
        self.decide(view, rng)
    }
}
