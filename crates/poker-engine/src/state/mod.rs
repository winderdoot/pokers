//! Poker table and hand state types.

pub mod pot;

/// Stable identifier for a seat at a poker table (`0..seat_count`).
pub type SeatId = usize;

pub use pot::{Pot, PotPayout, SeatContribution, build_pots, resolve_pots};
