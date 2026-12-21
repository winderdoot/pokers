//! Pure-Rust 5-card poker hand evaluator.
//!
//! Designed to be simple, zero-allocation, and composable by any community-card
//! [`Variant`](crate) (e.g., best 5 of 7 for Texas Hold'em, exact 2 + 3 for Omaha).

use std::fmt;

use crate::cards::Card;

/// Standard poker hand categories ordered from weakest to strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum HandCategory {
    HighCard = 0,
    OnePair = 1,
    TwoPair = 2,
    ThreeOfAKind = 3,
    Straight = 4,
    Flush = 5,
    FullHouse = 6,
    FourOfAKind = 7,
    StraightFlush = 8,
}

impl HandCategory {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => HandCategory::HighCard,
            1 => HandCategory::OnePair,
            2 => HandCategory::TwoPair,
            3 => HandCategory::ThreeOfAKind,
            4 => HandCategory::Straight,
            5 => HandCategory::Flush,
            6 => HandCategory::FullHouse,
            7 => HandCategory::FourOfAKind,
            8 => HandCategory::StraightFlush,
            _ => unreachable!("invalid HandCategory discriminant: {v}"),
        }
    }
}

impl fmt::Display for HandCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            HandCategory::HighCard => "High Card",
            HandCategory::OnePair => "One Pair",
            HandCategory::TwoPair => "Two Pair",
            HandCategory::ThreeOfAKind => "Three of a Kind",
            HandCategory::Straight => "Straight",
            HandCategory::Flush => "Flush",
            HandCategory::FullHouse => "Full House",
            HandCategory::FourOfAKind => "Four of a Kind",
            HandCategory::StraightFlush => "Straight Flush",
        };
        f.write_str(label)
    }
}

/// Comparable strength of an evaluated 5-card poker hand.
///
/// Internally packs the [`HandCategory`] and up to five 4-bit kicker ranks
/// (`2..=14`, or `0` when unused) into a single `u32` so hand comparison is a
/// direct integer comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HandRank(u32);

impl HandRank {
    /// Constructs a `HandRank` from a category and up to five tiebreaker ranks
    /// ordered from most significant to least significant.
    pub const fn new(category: HandCategory, kickers: [u8; 5]) -> Self {
        let packed = ((category as u32) << 20)
            | (((kickers[0] as u32) & 0xF) << 16)
            | (((kickers[1] as u32) & 0xF) << 12)
            | (((kickers[2] as u32) & 0xF) << 8)
            | (((kickers[3] as u32) & 0xF) << 4)
            | ((kickers[4] as u32) & 0xF);
        Self(packed)
    }

    /// Returns the hand's category (e.g., `FullHouse`, `TwoPair`).
    pub fn category(self) -> HandCategory {
        HandCategory::from_u8(((self.0 >> 20) & 0xF) as u8)
    }

    /// Returns the five tiebreaker rank values (`2..=14`, or `0` if unused).
    pub const fn kickers(self) -> [u8; 5] {
        [
            ((self.0 >> 16) & 0xF) as u8,
            ((self.0 >> 12) & 0xF) as u8,
            ((self.0 >> 8) & 0xF) as u8,
            ((self.0 >> 4) & 0xF) as u8,
            (self.0 & 0xF) as u8,
        ]
    }

    /// Returns `true` if this hand is an Ace-high straight flush (Royal Flush).
    pub fn is_royal_flush(self) -> bool {
        self.category() == HandCategory::StraightFlush && self.kickers()[0] == 14
    }

    /// Raw packed comparison score.
    pub const fn raw_score(self) -> u32 {
        self.0
    }
}

impl fmt::Display for HandRank {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_royal_flush() {
            f.write_str("Royal Flush")
        } else {
            write!(f, "{}", self.category())
        }
    }
}

/// Evaluates an exact 5-card poker hand under standard high-hand rules.
pub fn evaluate_5(cards: [Card; 5]) -> HandRank {
    let is_flush = cards[0].suit == cards[1].suit
        && cards[0].suit == cards[2].suit
        && cards[0].suit == cards[3].suit
        && cards[0].suit == cards[4].suit;

    let mut counts = [0u8; 15];
    for card in cards {
        counts[card.rank.value() as usize] += 1;
    }

    // Collect (count, rank) groups on the stack and sort by count desc, then rank desc.
    let mut groups = [(0u8, 0u8); 5];
    let mut group_len = 0usize;
    for rank in (2u8..=14).rev() {
        let count = counts[rank as usize];
        if count > 0 {
            groups[group_len] = (count, rank);
            group_len += 1;
        }
    }
    groups[..group_len].sort_unstable_by(|a, b| b.cmp(a));

    match group_len {
        2 => {
            // Either Four of a Kind (4, 1) or Full House (3, 2).
            if groups[0].0 == 4 {
                HandRank::new(HandCategory::FourOfAKind, [groups[0].1, groups[1].1, 0, 0, 0])
            } else {
                HandRank::new(HandCategory::FullHouse, [groups[0].1, groups[1].1, 0, 0, 0])
            }
        }
        3 => {
            // Either Three of a Kind (3, 1, 1) or Two Pair (2, 2, 1).
            if groups[0].0 == 3 {
                HandRank::new(
                    HandCategory::ThreeOfAKind,
                    [groups[0].1, groups[1].1, groups[2].1, 0, 0],
                )
            } else {
                HandRank::new(
                    HandCategory::TwoPair,
                    [groups[0].1, groups[1].1, groups[2].1, 0, 0],
                )
            }
        }
        4 => {
            // One Pair (2, 1, 1, 1).
            HandRank::new(
                HandCategory::OnePair,
                [groups[0].1, groups[1].1, groups[2].1, groups[3].1, 0],
            )
        }
        5 => {
            // All 5 ranks are distinct and already sorted descending in `groups`.
            let ranks = [
                groups[0].1,
                groups[1].1,
                groups[2].1,
                groups[3].1,
                groups[4].1,
            ];
            let straight_high = if ranks[0] - ranks[4] == 4 {
                Some(ranks[0])
            } else if ranks == [14, 5, 4, 3, 2] {
                // Wheel straight (A-2-3-4-5): 5 is the high card.
                Some(5)
            } else {
                None
            };

            match (is_flush, straight_high) {
                (true, Some(high)) => HandRank::new(HandCategory::StraightFlush, [high, 0, 0, 0, 0]),
                (true, None) => HandRank::new(HandCategory::Flush, ranks),
                (false, Some(high)) => HandRank::new(HandCategory::Straight, [high, 0, 0, 0, 0]),
                (false, None) => HandRank::new(HandCategory::HighCard, ranks),
            }
        }
        _ => unreachable!("5 cards with distinct ranks 2..=14 always form 2..=5 groups"),
    }
}

/// Evaluated 5-card hand rank paired with the exact five cards that formed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvaluatedHand {
    pub rank: HandRank,
    pub best_five: [Card; 5],
}

/// Separation of an evaluated hand into its core made-hand cards and its
/// meaningful kicker tiebreaker cards (ordered highest rank first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandHighlightBreakdown {
    /// Cards that directly form the hand category (e.g. the 2 cards of a Pair,
    /// the 4 cards of Two Pair, or all 5 cards of a Straight/Flush/Full House).
    pub primary: Vec<Card>,
    /// Relevant tiebreaker / kicker cards ordered from highest rank to lowest.
    pub kickers: Vec<Card>,
}

impl EvaluatedHand {
    /// Splits `best_five` into the core made-hand cards (`primary`) and the
    /// remaining kicker cards sorted descending by rank (`kickers`).
    pub fn primary_and_kickers(&self) -> HandHighlightBreakdown {
        let ranks = self.rank.kickers();
        let mut primary = Vec::with_capacity(5);
        let mut kickers = Vec::with_capacity(4);

        match self.rank.category() {
            HandCategory::Straight
            | HandCategory::Flush
            | HandCategory::FullHouse
            | HandCategory::StraightFlush => {
                primary.extend_from_slice(&self.best_five);
            }
            HandCategory::HighCard => {
                let top_rank = ranks[0];
                let mut picked_primary = false;
                for &card in &self.best_five {
                    if !picked_primary && card.rank.value() == top_rank {
                        primary.push(card);
                        picked_primary = true;
                    } else {
                        kickers.push(card);
                    }
                }
            }
            HandCategory::OnePair | HandCategory::ThreeOfAKind | HandCategory::FourOfAKind => {
                let core_rank = ranks[0];
                for &card in &self.best_five {
                    if card.rank.value() == core_rank {
                        primary.push(card);
                    } else {
                        kickers.push(card);
                    }
                }
            }
            HandCategory::TwoPair => {
                let high_pair = ranks[0];
                let low_pair = ranks[1];
                for &card in &self.best_five {
                    let v = card.rank.value();
                    if v == high_pair || v == low_pair {
                        primary.push(card);
                    } else {
                        kickers.push(card);
                    }
                }
            }
        }

        primary.sort_by_key(|c| std::cmp::Reverse(c.rank));
        kickers.sort_by_key(|c| std::cmp::Reverse(c.rank));
        HandHighlightBreakdown { primary, kickers }
    }

    /// Returns only the cards that actually matter for displaying this hand:
    /// the core made hand (`primary`) plus the meaningful kicker(s) (`kickers`).
    ///
    /// - When no opponent ties on the core hand (e.g. a Pair alone wins), returns
    ///   `primary` plus the single best high-card kicker (if any kickers exist).
    /// - When comparing against an opponent with the same category and core rank(s),
    ///   includes kickers up through the deciding tiebreaker (or all kickers on an exact tie).
    pub fn relevant_cards(&self, opponents: &[EvaluatedHand]) -> HandHighlightBreakdown {
        let mut full = self.primary_and_kickers();
        if full.kickers.is_empty() {
            return full;
        }

        // Always show at least the single best high-card kicker when kickers exist.
        let mut needed_kickers = 1usize;
        let my_cat = self.rank.category();
        let my_ranks = self.rank.kickers();
        let primary_rank_slots = match my_cat {
            HandCategory::TwoPair => 2,
            HandCategory::HighCard
            | HandCategory::OnePair
            | HandCategory::ThreeOfAKind
            | HandCategory::FourOfAKind => 1,
            _ => 0,
        };

        for opp in opponents {
            if opp.rank.category() != my_cat {
                continue;
            }
            let opp_ranks = opp.rank.kickers();
            if my_ranks[..primary_rank_slots] != opp_ranks[..primary_rank_slots] {
                continue;
            }
            // Same category and same primary rank(s): find the deciding kicker index.
            let mut deciding = full.kickers.len();
            for k_idx in 0..full.kickers.len() {
                let slot = primary_rank_slots + k_idx;
                if my_ranks[slot] != opp_ranks[slot] {
                    deciding = k_idx + 1;
                    break;
                }
            }
            needed_kickers = needed_kickers.max(deciding);
        }

        full.kickers.truncate(needed_kickers.min(full.kickers.len()));
        full
    }
}

/// Evaluates the strongest 5-card hand from any slice of 5 or more cards,
/// returning both its [`HandRank`] and the exact five cards used.
///
/// Returns `None` if fewer than 5 cards are provided.
pub fn evaluate_best_5_with_cards(cards: &[Card]) -> Option<EvaluatedHand> {
    let n = cards.len();
    if n < 5 {
        return None;
    }

    let mut best: Option<EvaluatedHand> = None;
    for a in 0..(n - 4) {
        for b in (a + 1)..(n - 3) {
            for c in (b + 1)..(n - 2) {
                for d in (c + 1)..(n - 1) {
                    for e in (d + 1)..n {
                        let combo = [cards[a], cards[b], cards[c], cards[d], cards[e]];
                        let rank = evaluate_5(combo);
                        if best.is_none_or(|prev| rank > prev.rank) {
                            best = Some(EvaluatedHand {
                                rank,
                                best_five: combo,
                            });
                        }
                    }
                }
            }
        }
    }
    best
}

/// Evaluates the strongest 5-card hand from any slice of 5 or more cards.
///
/// Returns `None` if fewer than 5 cards are provided.
pub fn evaluate_best_5(cards: &[Card]) -> Option<HandRank> {
    evaluate_best_5_with_cards(cards).map(|e| e.rank)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_5(s: &str) -> [Card; 5] {
        let cards: Vec<Card> = s
            .split_whitespace()
            .map(|tok| tok.parse::<Card>().expect("valid card"))
            .collect();
        cards.try_into().expect("expected exactly 5 cards")
    }

    fn parse_vec(s: &str) -> Vec<Card> {
        s.split_whitespace()
            .map(|tok| tok.parse::<Card>().expect("valid card"))
            .collect()
    }

    #[test]
    fn classifies_all_nine_categories_in_strict_order() {
        let hands = [
            (HandCategory::HighCard, "Ah Kd 9s 5c 2h"),
            (HandCategory::OnePair, "As Ad Kc 7h 3d"),
            (HandCategory::TwoPair, "Ks Kd 4c 4h 9s"),
            (HandCategory::ThreeOfAKind, "Qs Qd Qc 8h 2s"),
            (HandCategory::Straight, "9h 8d 7s 6c 5h"),
            (HandCategory::Flush, "Ah Jh 8h 4h 2h"),
            (HandCategory::FullHouse, "Th Td Ts 6c 6d"),
            (HandCategory::FourOfAKind, "7h 7d 7s 7c As"),
            (HandCategory::StraightFlush, "9s 8s 7s 6s 5s"),
        ];

        let ranks: Vec<HandRank> = hands
            .iter()
            .map(|(expected_cat, hand)| {
                let rank = evaluate_5(parse_5(hand));
                assert_eq!(rank.category(), *expected_cat, "hand: {hand}");
                rank
            })
            .collect();

        for pair in ranks.windows(2) {
            assert!(pair[0] < pair[1], "{:?} should be < {:?}", pair[0], pair[1]);
        }
    }

    #[test]
    fn royal_flush_beats_king_high_straight_flush() {
        let royal = evaluate_5(parse_5("As Ks Qs Js Ts"));
        let king_sf = evaluate_5(parse_5("Kh Qh Jh Th 9h"));
        assert!(royal.is_royal_flush());
        assert_eq!(royal.to_string(), "Royal Flush");
        assert!(!king_sf.is_royal_flush());
        assert!(royal > king_sf);
    }

    #[test]
    fn wheel_straight_and_steel_wheel_rank_as_five_high() {
        let wheel = evaluate_5(parse_5("Ah 2d 3s 4c 5h"));
        let six_high = evaluate_5(parse_5("2h 3d 4s 5c 6h"));
        assert_eq!(wheel.category(), HandCategory::Straight);
        assert_eq!(wheel.kickers()[0], 5);
        assert!(wheel < six_high);

        let steel_wheel = evaluate_5(parse_5("Ac 2c 3c 4c 5c"));
        let six_high_sf = evaluate_5(parse_5("2c 3c 4c 5c 6c"));
        assert_eq!(steel_wheel.category(), HandCategory::StraightFlush);
        assert_eq!(steel_wheel.kickers()[0], 5);
        assert!(steel_wheel < six_high_sf);
    }

    #[test]
    fn tiebreakers_within_each_category() {
        // High card: 5th kicker decides.
        assert!(evaluate_5(parse_5("As Kd Qc 9h 4s")) > evaluate_5(parse_5("Ad Kh Qs 9c 3d")));
        // Equal high cards of different suits tie.
        assert_eq!(
            evaluate_5(parse_5("As Kd Qc 9h 4s")),
            evaluate_5(parse_5("Ad Kh Qs 9c 4d"))
        );

        // One pair: pair rank, then kickers.
        assert!(evaluate_5(parse_5("Ks Kd 2c 3h 4s")) > evaluate_5(parse_5("Qs Qd Ac Kh Js")));
        assert!(evaluate_5(parse_5("Js Jd Ac Kh 5s")) > evaluate_5(parse_5("Jc Jh As Kd 4c")));

        // Two pair: top pair, second pair, kicker.
        assert!(evaluate_5(parse_5("As Ad 2c 2h 3s")) > evaluate_5(parse_5("Ks Kd Qc Qh As")));
        assert!(evaluate_5(parse_5("As Ad 5c 5h 2s")) > evaluate_5(parse_5("Ac Ah 4d 4s Ks")));
        assert!(evaluate_5(parse_5("As Ad 5c 5h Ks")) > evaluate_5(parse_5("Ac Ah 5d 5s Qs")));

        // Three of a kind: trips rank, then kickers.
        assert!(evaluate_5(parse_5("8s 8d 8c Ah 4s")) > evaluate_5(parse_5("8h 8c 8d As 3d")));

        // Flush: compares all 5 cards.
        assert!(evaluate_5(parse_5("Ah Kh Qh 9h 3h")) > evaluate_5(parse_5("As Ks Qs 9s 2s")));

        // Full house: trips rank beats pair rank.
        assert!(evaluate_5(parse_5("9s 9d 9c 2h 2s")) > evaluate_5(parse_5("8s 8d 8c Ah As")));
        assert!(evaluate_5(parse_5("9s 9d 9c Kh Ks")) > evaluate_5(parse_5("9h 9c 9d Qh Qs")));

        // Four of a kind: quad rank, then kicker.
        assert!(evaluate_5(parse_5("Ts Td Tc Th As")) > evaluate_5(parse_5("Ts Td Tc Th Ks")));
    }

    #[test]
    fn evaluate_best_5_from_seven_cards() {
        assert_eq!(evaluate_best_5(&parse_vec("As Kd Qc Jh")), None);

        // Board has a pair of Kings; player holds AK -> two pair? No, trips Kings!
        let seven = parse_vec("As Kh Kd Kc 7d 4s 2c");
        let rank = evaluate_best_5(&seven).expect("7 cards");
        assert_eq!(rank.category(), HandCategory::ThreeOfAKind);
        assert_eq!(rank.kickers(), [13, 14, 7, 0, 0]);

        // Board plays a Broadway straight; hole cards don't improve it.
        let board_straight = parse_vec("2c 3d Ah Kd Qs Jc Th");
        let eval = evaluate_best_5_with_cards(&board_straight).expect("7 cards");
        assert_eq!(eval.rank.category(), HandCategory::Straight);
        assert_eq!(eval.rank.kickers()[0], 14);
        let expected_five = parse_5("Ah Kd Qs Jc Th");
        for card in expected_five {
            assert!(eval.best_five.contains(&card), "missing {card} in best_five");
        }
    }

    #[test]
    fn relevant_cards_separates_primary_hand_from_kickers() {
        // Pair of Kings with A-9-4 kickers beating Pair of Jacks -> pair + best kicker (A) only.
        let kings = evaluate_best_5_with_cards(&parse_vec("Ks Kd Ac 9h 4s")).unwrap();
        let jacks = evaluate_best_5_with_cards(&parse_vec("Js Jd Qh 8c 3d")).unwrap();
        let solo = kings.relevant_cards(&[jacks]);
        assert_eq!(solo.primary.len(), 2);
        assert!(solo.primary.iter().all(|c| c.rank.value() == 13));
        assert_eq!(solo.kickers.len(), 1);
        assert_eq!(solo.kickers[0].rank.value(), 14);

        // Pair of Kings vs Pair of Kings where the 2nd kicker (9 vs 8) decides -> includes A and 9.
        let kings_lower_kicker = evaluate_best_5_with_cards(&parse_vec("Kh Kc Ad 8s 4c")).unwrap();
        let tied_pair = kings.relevant_cards(&[kings_lower_kicker]);
        assert_eq!(tied_pair.primary.len(), 2);
        assert_eq!(tied_pair.kickers.len(), 2);
        assert_eq!(tied_pair.kickers[0].rank.value(), 14);
        assert_eq!(tied_pair.kickers[1].rank.value(), 9);

        // Full House / Straight / Flush use all 5 cards as primary with no kickers.
        let full_house = evaluate_best_5_with_cards(&parse_vec("Th Td Ts 6c 6d")).unwrap();
        let fh_rel = full_house.relevant_cards(&[]);
        assert_eq!(fh_rel.primary.len(), 5);
        assert!(fh_rel.kickers.is_empty());

        // Two Pair has 4 primary cards and 1 kicker.
        let two_pair = evaluate_best_5_with_cards(&parse_vec("Ks Kd 4c 4h As")).unwrap();
        let tp_rel = two_pair.relevant_cards(&[]);
        assert_eq!(tp_rel.primary.len(), 4);
        assert_eq!(tp_rel.kickers.len(), 1);
        assert_eq!(tp_rel.kickers[0].rank.value(), 14);

        // High Card has 1 primary (top card) + 1 best kicker when uncontested.
        let high_card = evaluate_best_5_with_cards(&parse_vec("Ah Kd 9s 5c 2h")).unwrap();
        let hc_rel = high_card.relevant_cards(&[]);
        assert_eq!(hc_rel.primary.len(), 1);
        assert_eq!(hc_rel.primary[0].rank.value(), 14);
        assert_eq!(hc_rel.kickers.len(), 1);
        assert_eq!(hc_rel.kickers[0].rank.value(), 13);
    }
}
