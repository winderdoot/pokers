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
    }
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
}
