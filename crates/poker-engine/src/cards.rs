//! Core playing card and deck primitives.

use std::fmt;
use std::str::FromStr;

use rand::Rng;
use rand::seq::SliceRandom;

/// Standard four-suit playing card suit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Suit {
    Clubs = 0,
    Diamonds = 1,
    Hearts = 2,
    Spades = 3,
}

impl Suit {
    /// All four suits in canonical order.
    pub const ALL: [Suit; 4] = [Suit::Clubs, Suit::Diamonds, Suit::Hearts, Suit::Spades];

    /// Single-character ASCII code (`c`, `d`, `h`, `s`).
    pub const fn as_char(self) -> char {
        match self {
            Suit::Clubs => 'c',
            Suit::Diamonds => 'd',
            Suit::Hearts => 'h',
            Suit::Spades => 's',
        }
    }
}

impl fmt::Display for Suit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_char())
    }
}

/// Playing card rank from `Two` (2) up to `Ace` (14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Rank {
    Two = 2,
    Three = 3,
    Four = 4,
    Five = 5,
    Six = 6,
    Seven = 7,
    Eight = 8,
    Nine = 9,
    Ten = 10,
    Jack = 11,
    Queen = 12,
    King = 13,
    Ace = 14,
}

impl Rank {
    /// All 13 ranks in ascending order (2 through A).
    pub const ALL: [Rank; 13] = [
        Rank::Two,
        Rank::Three,
        Rank::Four,
        Rank::Five,
        Rank::Six,
        Rank::Seven,
        Rank::Eight,
        Rank::Nine,
        Rank::Ten,
        Rank::Jack,
        Rank::Queen,
        Rank::King,
        Rank::Ace,
    ];

    /// The 9 ranks used in Short Deck (6+) poker (6 through A).
    pub const SHORT_DECK: [Rank; 9] = [
        Rank::Six,
        Rank::Seven,
        Rank::Eight,
        Rank::Nine,
        Rank::Ten,
        Rank::Jack,
        Rank::Queen,
        Rank::King,
        Rank::Ace,
    ];

    /// Numeric rank value (2..=14, with Ace = 14).
    pub const fn value(self) -> u8 {
        self as u8
    }

    /// Single-character ASCII code (`2`..`9`, `T`, `J`, `Q`, `K`, `A`).
    pub const fn as_char(self) -> char {
        match self {
            Rank::Two => '2',
            Rank::Three => '3',
            Rank::Four => '4',
            Rank::Five => '5',
            Rank::Six => '6',
            Rank::Seven => '7',
            Rank::Eight => '8',
            Rank::Nine => '9',
            Rank::Ten => 'T',
            Rank::Jack => 'J',
            Rank::Queen => 'Q',
            Rank::King => 'K',
            Rank::Ace => 'A',
        }
    }
}

impl fmt::Display for Rank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_char())
    }
}

/// A single playing card identified by its rank and suit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Card {
    pub rank: Rank,
    pub suit: Suit,
}

impl Card {
    pub const fn new(rank: Rank, suit: Suit) -> Self {
        Self { rank, suit }
    }
}

impl fmt::Display for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.rank, self.suit)
    }
}

/// Error returned when parsing a card from a two-character string (e.g. `"As"`, `"Td"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseCardError(pub String);

impl fmt::Display for ParseCardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid card: '{}'", self.0)
    }
}

impl std::error::Error for ParseCardError {}

impl FromStr for Card {
    type Err = ParseCardError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut chars = s.chars();
        let (Some(r), Some(su), None) = (chars.next(), chars.next(), chars.next()) else {
            return Err(ParseCardError(s.to_string()));
        };

        let rank = match r.to_ascii_uppercase() {
            '2' => Rank::Two,
            '3' => Rank::Three,
            '4' => Rank::Four,
            '5' => Rank::Five,
            '6' => Rank::Six,
            '7' => Rank::Seven,
            '8' => Rank::Eight,
            '9' => Rank::Nine,
            'T' => Rank::Ten,
            'J' => Rank::Jack,
            'Q' => Rank::Queen,
            'K' => Rank::King,
            'A' => Rank::Ace,
            _ => return Err(ParseCardError(s.to_string())),
        };

        let suit = match su.to_ascii_lowercase() {
            'c' => Suit::Clubs,
            'd' => Suit::Diamonds,
            'h' => Suit::Hearts,
            's' => Suit::Spades,
            _ => return Err(ParseCardError(s.to_string())),
        };

        Ok(Card::new(rank, suit))
    }
}

/// A deck of playing cards that supports deterministic shuffling and dealing.
///
/// Cards are dealt from the end of the internal vector (`pop`) in $O(1)$ time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deck {
    cards: Vec<Card>,
}

impl Deck {
    /// Builds an unshuffled standard 52-card deck.
    pub fn standard_52() -> Self {
        let mut cards = Vec::with_capacity(52);
        for suit in Suit::ALL {
            for rank in Rank::ALL {
                cards.push(Card::new(rank, suit));
            }
        }
        Self { cards }
    }

    /// Builds an unshuffled 36-card Short Deck (6 through A in all four suits).
    pub fn short_36() -> Self {
        let mut cards = Vec::with_capacity(36);
        for suit in Suit::ALL {
            for rank in Rank::SHORT_DECK {
                cards.push(Card::new(rank, suit));
            }
        }
        Self { cards }
    }

    /// Builds a deck from an explicit sequence of cards (last card is dealt first).
    pub fn from_cards(cards: impl IntoIterator<Item = Card>) -> Self {
        Self {
            cards: cards.into_iter().collect(),
        }
    }

    /// Shuffles the remaining cards in-place using the provided RNG.
    pub fn shuffle<R: Rng + ?Sized>(&mut self, rng: &mut R) {
        self.cards.shuffle(rng);
    }

    /// Deals a single card from the top of the deck, or `None` if empty.
    pub fn deal(&mut self) -> Option<Card> {
        self.cards.pop()
    }

    /// Deals `n` cards from the top of the deck.
    ///
    /// Returns `None` without modifying the deck if fewer than `n` cards remain.
    pub fn deal_n(&mut self, n: usize) -> Option<Vec<Card>> {
        if self.cards.len() < n {
            return None;
        }
        let mut dealt = Vec::with_capacity(n);
        for _ in 0..n {
            if let Some(card) = self.cards.pop() {
                dealt.push(card);
            }
        }
        Some(dealt)
    }

    /// Number of cards remaining in the deck.
    pub fn len(&self) -> usize {
        self.cards.len()
    }

    /// Returns `true` if no cards remain in the deck.
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// Slice of remaining cards in the deck.
    pub fn remaining(&self) -> &[Card] {
        &self.cards
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;

    #[test]
    fn standard_52_has_52_unique_cards() {
        let deck = Deck::standard_52();
        assert_eq!(deck.len(), 52);
        let unique: HashSet<Card> = deck.remaining().iter().copied().collect();
        assert_eq!(unique.len(), 52);
    }

    #[test]
    fn short_36_has_36_unique_cards_six_through_ace() {
        let deck = Deck::short_36();
        assert_eq!(deck.len(), 36);
        let unique: HashSet<Card> = deck.remaining().iter().copied().collect();
        assert_eq!(unique.len(), 36);
        assert!(deck.remaining().iter().all(|c| c.rank >= Rank::Six));
    }

    #[test]
    fn shuffle_is_deterministic_with_seed() {
        let mut rng_a = StdRng::seed_from_u64(42);
        let mut rng_b = StdRng::seed_from_u64(42);

        let mut deck_a = Deck::standard_52();
        let mut deck_b = Deck::standard_52();
        deck_a.shuffle(&mut rng_a);
        deck_b.shuffle(&mut rng_b);

        assert_eq!(deck_a, deck_b);
        assert_ne!(deck_a, Deck::standard_52());
    }

    #[test]
    fn deal_and_deal_n_behave_atomically() {
        let mut deck = Deck::standard_52();
        let first = deck.deal().expect("should deal a card");
        assert_eq!(first, Card::new(Rank::Ace, Suit::Spades));
        assert_eq!(deck.len(), 51);

        let batch = deck.deal_n(5).expect("should deal 5 cards");
        assert_eq!(batch.len(), 5);
        assert_eq!(deck.len(), 46);

        // Requesting more than remaining returns None without mutating the deck.
        assert_eq!(deck.deal_n(47), None);
        assert_eq!(deck.len(), 46);

        let rest = deck.deal_n(46).expect("should deal remaining cards");
        assert_eq!(rest.len(), 46);
        assert!(deck.is_empty());
        assert_eq!(deck.deal(), None);
    }

    #[test]
    fn card_parse_and_display_roundtrip() {
        for suit in Suit::ALL {
            for rank in Rank::ALL {
                let card = Card::new(rank, suit);
                let text = card.to_string();
                let parsed: Card = text.parse().expect("valid card string");
                assert_eq!(parsed, card);
            }
        }

        assert!("as".parse::<Card>().is_ok());
        assert!("TD".parse::<Card>().is_ok());
        assert!("1s".parse::<Card>().is_err());
        assert!("Ax".parse::<Card>().is_err());
        assert!("Asd".parse::<Card>().is_err());
        assert!("".parse::<Card>().is_err());
    }
}
