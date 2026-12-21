//! Synchronous, deterministic bot interface and built-in baseline bots.
//!
//! Bots in `poker-engine` are intentionally lightweight and synchronous with no
//! network or async dependencies. Async/LLM bots live outside `poker-engine` and
//! interact with [`Table`](crate::Table) through the same [`PlayerView`] -> [`PlayerAction`] boundary.

pub mod basic;

use rand::RngCore;

use crate::state::{PlayerAction, PlayerView};

pub use basic::{CallingStationBot, RandomBot, TightAggressiveBot};

/// A synchronous poker bot that chooses a [`PlayerAction`] from a sanitized [`PlayerView`].
pub trait Bot: Send {
    /// Display name for this bot.
    fn name(&self) -> &str;

    /// Chooses a legal action given the bot's sanitized view of the table and an injectable RNG.
    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction;
}
