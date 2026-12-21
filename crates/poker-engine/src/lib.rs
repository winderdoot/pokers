//! Pure-Rust poker engine (cards, hand evaluation, table/betting rules, bots, and simulation).

pub mod cards;
pub mod eval;

pub use cards::{Card, Deck, ParseCardError, Rank, Suit};
pub use eval::{HandCategory, HandRank, evaluate_5, evaluate_best_5};

/// Crate identifier helper.
pub fn engine_name() -> &'static str {
    "poker-engine"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_name_is_defined() {
        assert_eq!(engine_name(), "poker-engine");
    }
}
