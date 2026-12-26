//! Poker variant abstraction, street definitions, and betting/blind configurations.

pub mod holdem;

use std::fmt;

use crate::cards::{Card, Deck};
use crate::eval::{EvaluatedHand, HandRank};

pub use holdem::TexasHoldem;

/// Betting rounds in a community-card poker hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Street {
    Preflop,
    Flop,
    Turn,
    River,
}

impl Street {
    /// Returns the next street in the hand, or `None` after the River.
    pub const fn next(self) -> Option<Street> {
        match self {
            Street::Preflop => Some(Street::Flop),
            Street::Flop => Some(Street::Turn),
            Street::Turn => Some(Street::River),
            Street::River => None,
        }
    }
}

impl fmt::Display for Street {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Street::Preflop => "Preflop",
            Street::Flop => "Flop",
            Street::Turn => "Turn",
            Street::River => "River",
        };
        f.write_str(label)
    }
}

/// Betting limit rules for a poker variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BettingLimit {
    /// Players may bet or raise up to their entire stack.
    NoLimit,
    /// Maximum bet/raise is capped by the current pot size (e.g., PLO).
    PotLimit,
    /// Bets and raises are fixed increments (`small_bet` on early streets, `big_bet` on late streets).
    FixedLimit { small_bet: u64, big_bet: u64 },
}

/// Forced bets posted at the start of a hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForcedBets {
    pub small_blind: u64,
    pub big_blind: u64,
    pub ante: u64,
}

impl ForcedBets {
    /// Creates a standard small-blind / big-blind structure with no ante.
    pub const fn blinds(small_blind: u64, big_blind: u64) -> Self {
        Self {
            small_blind,
            big_blind,
            ante: 0,
        }
    }

    /// Creates a forced-bet structure with blinds and a per-player ante.
    pub const fn with_ante(small_blind: u64, big_blind: u64, ante: u64) -> Self {
        Self {
            small_blind,
            big_blind,
            ante,
        }
    }
}

/// A single level in a tournament blind schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlindLevel {
    /// Number of hands played at this level before advancing, or `None` to stay indefinitely.
    pub hands_per_level: Option<u32>,
    pub forced_bets: ForcedBets,
}

/// Blind schedule for Sit-and-Go / tournament play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlindSchedule {
    levels: Vec<BlindLevel>,
}

impl BlindSchedule {
    /// A constant blind level that never escalates.
    pub fn fixed(forced_bets: ForcedBets) -> Self {
        Self {
            levels: vec![BlindLevel {
                hands_per_level: None,
                forced_bets,
            }],
        }
    }

    /// Standard Heads-Up 100 BB freezeout schedule (no ante, escalating every 20 hands,
    /// clamped strictly at `200/400`).
    pub fn heads_up_100bb_20h() -> Self {
        Self::new(vec![
            BlindLevel {
                hands_per_level: Some(20),
                forced_bets: ForcedBets::blinds(50, 100),
            },
            BlindLevel {
                hands_per_level: Some(20),
                forced_bets: ForcedBets::blinds(75, 150),
            },
            BlindLevel {
                hands_per_level: Some(20),
                forced_bets: ForcedBets::blinds(100, 200),
            },
            BlindLevel {
                hands_per_level: Some(20),
                forced_bets: ForcedBets::blinds(150, 300),
            },
            BlindLevel {
                hands_per_level: None,
                forced_bets: ForcedBets::blinds(200, 400),
            },
        ])
    }

    /// Creates a multi-level blind schedule. Panics if `levels` is empty.
    pub fn new(levels: Vec<BlindLevel>) -> Self {
        assert!(!levels.is_empty(), "BlindSchedule must have at least one level");
        Self { levels }
    }

    /// Returns the active [`ForcedBets`] for a 1-indexed `hand_number`.
    ///
    /// Once all finite levels have been played, stays on the final level.
    pub fn forced_bets_for_hand(&self, hand_number: u64) -> ForcedBets {
        let mut remaining = hand_number.saturating_sub(1);
        for level in &self.levels {
            match level.hands_per_level {
                Some(count) if count > 0 && remaining >= u64::from(count) => {
                    remaining -= u64::from(count);
                }
                _ => return level.forced_bets,
            }
        }
        self.levels
            .last()
            .expect("BlindSchedule is non-empty")
            .forced_bets
    }

    /// Returns all configured blind levels.
    pub fn levels(&self) -> &[BlindLevel] {
        &self.levels
    }
}

/// Defines the variant-specific rules for a community-card poker game.
pub trait Variant: Send + Sync {
    /// Human-readable variant name (e.g., `"Texas Hold'em"`).
    fn name(&self) -> &'static str;

    /// Constructs a fresh, unshuffled deck for this variant.
    fn build_deck(&self) -> Deck;

    /// Number of private hole cards dealt to each active player.
    fn hole_card_count(&self) -> usize;

    /// Number of new community cards dealt onto the board at the start of `street`.
    fn board_cards_for_street(&self, street: Street) -> usize;

    /// Betting limit structure for this variant.
    fn betting_limit(&self) -> BettingLimit;

    /// Evaluates a player's best legal hand from their `hole` cards and the shared `board`.
    ///
    /// Returns `None` if the provided cards do not form a valid hand for this variant.
    fn evaluate_hand(&self, hole: &[Card], board: &[Card]) -> Option<HandRank> {
        self.evaluate_best_hand(hole, board).map(|e| e.rank)
    }

    /// Evaluates a player's best legal 5-card hand, returning both the [`HandRank`]
    /// and the exact five cards that formed it.
    fn evaluate_best_hand(&self, hole: &[Card], board: &[Card]) -> Option<EvaluatedHand>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn street_progression() {
        assert_eq!(Street::Preflop.next(), Some(Street::Flop));
        assert_eq!(Street::Flop.next(), Some(Street::Turn));
        assert_eq!(Street::Turn.next(), Some(Street::River));
        assert_eq!(Street::River.next(), None);
    }

    #[test]
    fn blind_schedule_advances_and_clamps_to_last_level() {
        let schedule = BlindSchedule::new(vec![
            BlindLevel {
                hands_per_level: Some(3),
                forced_bets: ForcedBets::blinds(10, 20),
            },
            BlindLevel {
                hands_per_level: Some(2),
                forced_bets: ForcedBets::with_ante(25, 50, 5),
            },
            BlindLevel {
                hands_per_level: None,
                forced_bets: ForcedBets::with_ante(50, 100, 10),
            },
        ]);

        assert_eq!(schedule.forced_bets_for_hand(1), ForcedBets::blinds(10, 20));
        assert_eq!(schedule.forced_bets_for_hand(3), ForcedBets::blinds(10, 20));
        assert_eq!(
            schedule.forced_bets_for_hand(4),
            ForcedBets::with_ante(25, 50, 5)
        );
        assert_eq!(
            schedule.forced_bets_for_hand(5),
            ForcedBets::with_ante(25, 50, 5)
        );
        assert_eq!(
            schedule.forced_bets_for_hand(6),
            ForcedBets::with_ante(50, 100, 10)
        );
        assert_eq!(
            schedule.forced_bets_for_hand(999),
            ForcedBets::with_ante(50, 100, 10)
        );
    }

    #[test]
    fn heads_up_100bb_20h_clamps_at_200_400() {
        let schedule = BlindSchedule::heads_up_100bb_20h();
        assert_eq!(schedule.forced_bets_for_hand(1), ForcedBets::blinds(50, 100));
        assert_eq!(schedule.forced_bets_for_hand(20), ForcedBets::blinds(50, 100));
        assert_eq!(schedule.forced_bets_for_hand(21), ForcedBets::blinds(75, 150));
        assert_eq!(schedule.forced_bets_for_hand(41), ForcedBets::blinds(100, 200));
        assert_eq!(schedule.forced_bets_for_hand(61), ForcedBets::blinds(150, 300));
        assert_eq!(schedule.forced_bets_for_hand(81), ForcedBets::blinds(200, 400));
        assert_eq!(schedule.forced_bets_for_hand(1000), ForcedBets::blinds(200, 400));
    }
}
