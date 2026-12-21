//! Sanitized per-seat table views that enforce information hiding.

use crate::cards::Card;
use crate::rules::{ForcedBets, Street};
use crate::state::SeatId;
use crate::state::action::{LegalActions, PlayerAction};
use crate::state::pot::Pot;

/// Public status of a seat at the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatStatus {
    Active,
    Folded,
    AllIn,
    Eliminated,
}

/// Publicly visible state for a single seat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicSeatView {
    pub seat: SeatId,
    pub name: String,
    pub stack: u64,
    pub committed_this_street: u64,
    pub committed_this_hand: u64,
    pub status: SeatStatus,
    pub finish_place: Option<usize>,
    /// Populated only when this seat's cards were revealed at showdown.
    pub revealed_cards: Option<Vec<Card>>,
}

/// Public record of an action taken during the current hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionRecord {
    pub street: Street,
    pub seat: SeatId,
    pub action: PlayerAction,
    pub chips_committed: u64,
}

/// Sanitized snapshot of the table from a specific seat's perspective.
///
/// Opponents' unrevealed hole cards are never present in this struct, making it
/// safe to pass directly to bots, LLM prompts, and hot-seat UI views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerView {
    pub viewer: SeatId,
    pub hand_number: u64,
    pub street: Option<Street>,
    pub board: Vec<Card>,
    /// The viewing seat's own hole cards (empty if eliminated or between hands).
    pub hole_cards: Vec<Card>,
    pub pots: Vec<Pot>,
    pub dealer: SeatId,
    pub acting_seat: Option<SeatId>,
    pub blinds: ForcedBets,
    /// Present only when `acting_seat == Some(viewer)`.
    pub legal_actions: Option<LegalActions>,
    pub seats: Vec<PublicSeatView>,
    pub action_history: Vec<ActionRecord>,
}
