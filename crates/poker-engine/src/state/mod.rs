//! Poker table and hand state machine types.

pub mod action;
pub mod event;
pub mod hand;
pub mod pot;
pub mod table;
pub mod view;

/// Stable identifier for a seat at a poker table (`0..seat_count`).
pub type SeatId = usize;

pub use action::{BetRange, EngineError, LegalActions, PlayerAction};
pub use event::{BlindKind, GameEvent};
pub use hand::{HandSeat, HandState};
pub use pot::{Pot, PotPayout, SeatContribution, build_pots, resolve_pots};
pub use table::{Table, TableConfig, TablePhase, TableSeat};
pub use view::{ActionRecord, PlayerView, PublicSeatView, SeatStatus};
