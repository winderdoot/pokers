//! Texas Hold'em variant rules.

use crate::cards::{Card, Deck};
use crate::eval::{EvaluatedHand, evaluate_best_5_with_cards};
use crate::rules::{BettingLimit, Street, Variant};

/// Standard Texas Hold'em (52-card deck, 2 hole cards, 5 community cards).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexasHoldem {
    betting_limit: BettingLimit,
}

impl TexasHoldem {
    /// No-Limit Texas Hold'em.
    pub const fn no_limit() -> Self {
        Self {
            betting_limit: BettingLimit::NoLimit,
        }
    }

    /// Texas Hold'em with a custom [`BettingLimit`] (e.g., Pot-Limit or Fixed-Limit).
    pub const fn with_limit(betting_limit: BettingLimit) -> Self {
        Self { betting_limit }
    }
}

impl Default for TexasHoldem {
    fn default() -> Self {
        Self::no_limit()
    }
}

impl Variant for TexasHoldem {
    fn name(&self) -> &'static str {
        "Texas Hold'em"
    }

    fn build_deck(&self) -> Deck {
        Deck::standard_52()
    }

    fn hole_card_count(&self) -> usize {
        2
    }

    fn board_cards_for_street(&self, street: Street) -> usize {
        match street {
            Street::Preflop => 0,
            Street::Flop => 3,
            Street::Turn => 1,
            Street::River => 1,
        }
    }

    fn betting_limit(&self) -> BettingLimit {
        self.betting_limit
    }

    fn evaluate_best_hand(&self, hole: &[Card], board: &[Card]) -> Option<EvaluatedHand> {
        if hole.len() != self.hole_card_count() || hole.len() + board.len() < 5 {
            return None;
        }
        let mut combined = Vec::with_capacity(hole.len() + board.len());
        combined.extend_from_slice(hole);
        combined.extend_from_slice(board);
        evaluate_best_5_with_cards(&combined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::HandCategory;

    fn parse_cards(s: &str) -> Vec<Card> {
        s.split_whitespace()
            .map(|tok| tok.parse::<Card>().expect("valid card"))
            .collect()
    }

    #[test]
    fn holdem_variant_parameters() {
        let holdem = TexasHoldem::no_limit();
        assert_eq!(holdem.name(), "Texas Hold'em");
        assert_eq!(holdem.build_deck().len(), 52);
        assert_eq!(holdem.hole_card_count(), 2);
        assert_eq!(holdem.board_cards_for_street(Street::Preflop), 0);
        assert_eq!(holdem.board_cards_for_street(Street::Flop), 3);
        assert_eq!(holdem.board_cards_for_street(Street::Turn), 1);
        assert_eq!(holdem.board_cards_for_street(Street::River), 1);
        assert_eq!(holdem.betting_limit(), BettingLimit::NoLimit);
    }

    #[test]
    fn holdem_evaluates_best_five_of_seven() {
        let holdem = TexasHoldem::no_limit();
        let board = parse_cards("Ah Kh 9h 4c 2d");

        // Player A makes the Ace-high nut flush with Qh 3s (1 hole card + 4? No: 3 hearts on board + Qh = 4 hearts, not flush!).
        // Player A holds Qh Jh -> Ace-high flush.
        let hole_a = parse_cards("Qh Jh");
        // Player B holds Ac Ad -> Three Aces.
        let hole_b = parse_cards("Ac Ad");

        let rank_a = holdem.evaluate_hand(&hole_a, &board).expect("valid hand");
        let rank_b = holdem.evaluate_hand(&hole_b, &board).expect("valid hand");

        assert_eq!(rank_a.category(), HandCategory::Flush);
        assert_eq!(rank_b.category(), HandCategory::ThreeOfAKind);
        assert!(rank_a > rank_b);
    }

    #[test]
    fn holdem_rejects_invalid_card_counts() {
        let holdem = TexasHoldem::no_limit();
        let board = parse_cards("Ah Kh 9h 4c 2d");

        // Wrong hole card count (e.g. 3 cards instead of 2).
        assert_eq!(holdem.evaluate_hand(&parse_cards("As Ks Qs"), &board), None);
        // Too few total cards (preflop).
        assert_eq!(holdem.evaluate_hand(&parse_cards("As Ks"), &[]), None);
    }
}
