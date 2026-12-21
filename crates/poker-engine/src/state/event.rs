//! Structured events emitted on every engine state transition.

use crate::cards::Card;
use crate::eval::HandRank;
use crate::rules::{ForcedBets, Street};
use crate::state::SeatId;
use crate::state::action::PlayerAction;

/// Type of forced bet posted at the start of a hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlindKind {
    Ante,
    SmallBlind,
    BigBlind,
}

/// Event emitted when the table or hand state advances.
///
/// Public events deliberately omit private hole cards until showdown so the
/// event stream can be safely consumed by hand logs, UI animations, and stats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameEvent {
    HandStarted {
        hand_number: u64,
        dealer: SeatId,
        blinds: ForcedBets,
    },
    BlindPosted {
        seat: SeatId,
        amount: u64,
        kind: BlindKind,
        is_all_in: bool,
    },
    HoleCardsDealt {
        seat: SeatId,
        count: usize,
    },
    ActionTaken {
        seat: SeatId,
        action: PlayerAction,
        chips_committed: u64,
        is_all_in: bool,
    },
    StreetDealt {
        street: Street,
        cards: Vec<Card>,
    },
    ShowdownRevealed {
        seat: SeatId,
        hole_cards: Vec<Card>,
        hand_rank: HandRank,
        best_five: [Card; 5],
    },
    PotAwarded {
        pot_index: usize,
        amount: u64,
        awards: Vec<(SeatId, u64)>,
    },
    PlayerEliminated {
        seat: SeatId,
        finish_place: usize,
    },
    HandEnded {
        hand_number: u64,
    },
    TournamentEnded {
        winner: SeatId,
    },
}
