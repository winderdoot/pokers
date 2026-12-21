use poker_engine::{Card, Rank, Suit};
use slint::SharedString;

use crate::CardData;

pub const RANKS: [&str; 13] = [
    "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K", "A",
];

pub fn suit_symbol(suit_index: i32) -> &'static str {
    match suit_index {
        0 => "♠",
        1 => "♥",
        2 => "♦",
        _ => "♣",
    }
}

pub fn make_card(rank: &str, suit_index: i32, face_up: bool, dealt: bool) -> CardData {
    CardData {
        rank: SharedString::from(rank),
        suit: SharedString::from(suit_symbol(suit_index)),
        suit_index,
        face_up,
        dealt,
        highlight_kind: 0,
        highlight_tier: 0,
    }
}

/// Converts a `poker_engine::Card` into a Slint `CardData` struct with optional highlight state.
///
/// `highlight_kind`: `0` = none, `1` = primary made hand, `2` = kicker / tiebreaker.
pub fn card_to_slint_highlighted(
    card: Card,
    face_up: bool,
    dealt: bool,
    highlight_kind: i32,
    highlight_tier: i32,
) -> CardData {
    let mut data = card_to_slint(card, face_up, dealt);
    data.highlight_kind = highlight_kind;
    data.highlight_tier = highlight_tier;
    data
}

/// Converts a `poker_engine::Card` into a Slint `CardData` struct.
pub fn card_to_slint(card: Card, face_up: bool, dealt: bool) -> CardData {
    let rank = match card.rank {
        Rank::Two => "2",
        Rank::Three => "3",
        Rank::Four => "4",
        Rank::Five => "5",
        Rank::Six => "6",
        Rank::Seven => "7",
        Rank::Eight => "8",
        Rank::Nine => "9",
        Rank::Ten => "10",
        Rank::Jack => "J",
        Rank::Queen => "Q",
        Rank::King => "K",
        Rank::Ace => "A",
    };
    let suit_index = match card.suit {
        Suit::Spades => 0,
        Suit::Hearts => 1,
        Suit::Diamonds => 2,
        Suit::Clubs => 3,
    };
    make_card(rank, suit_index, face_up, dealt)
}

/// Empty (undealt) card slot placeholder for community or hole card slots.
pub fn empty_card_slot() -> CardData {
    make_card("", 0, false, false)
}

/// Formats a `poker_engine::Card` with Unicode suit symbols for hand logs (e.g. `A♠`, `10♥`).
pub fn format_card_pretty(card: Card) -> String {
    let data = card_to_slint(card, true, true);
    format!("{}{}", data.rank, data.suit)
}

/// Builds a standard 52-card deck grouped by suit (`♠`, `♥`, `♦`, `♣`) and sorted `2..A`.
pub fn build_full_deck() -> Vec<CardData> {
    let mut cards = Vec::with_capacity(52);
    for suit_idx in 0..4 {
        for rank in RANKS {
            cards.push(make_card(rank, suit_idx, true, true));
        }
    }
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_deck_has_52_ordered_cards() {
        let deck = build_full_deck();
        assert_eq!(deck.len(), 52);
        assert_eq!(deck[0].rank.as_str(), "2");
        assert_eq!(deck[0].suit.as_str(), "♠");
        assert_eq!(deck[12].rank.as_str(), "A");
        assert_eq!(deck[12].suit.as_str(), "♠");
        assert_eq!(deck[51].rank.as_str(), "A");
        assert_eq!(deck[51].suit.as_str(), "♣");
        assert!(deck.iter().all(|c| c.face_up && c.dealt));
    }

    #[test]
    fn card_to_slint_maps_ranks_and_suits() {
        let ten_hearts = card_to_slint(Card::new(Rank::Ten, Suit::Hearts), true, true);
        assert_eq!(ten_hearts.rank.as_str(), "10");
        assert_eq!(ten_hearts.suit.as_str(), "♥");
        assert_eq!(ten_hearts.suit_index, 1);

        let ace_spades = card_to_slint(Card::new(Rank::Ace, Suit::Spades), false, true);
        assert_eq!(ace_spades.rank.as_str(), "A");
        assert_eq!(ace_spades.suit.as_str(), "♠");
        assert_eq!(ace_spades.suit_index, 0);
        assert!(!ace_spades.face_up);
    }
}
