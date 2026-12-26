//! Pure-Rust poker engine (cards, hand evaluation, table/betting rules, bots, and simulation).

pub mod bot;
pub mod cards;
pub mod eval;
pub mod rules;
pub mod sim;
pub mod state;
pub mod stats;

pub use bot::Bot;
pub use cards::{Card, Deck, ParseCardError, Rank, Suit};
pub use eval::{
    EvaluatedHand, HandCategory, HandHighlightBreakdown, HandRank, evaluate_5, evaluate_best_5,
    evaluate_best_5_with_cards,
};
pub use rules::{BettingLimit, BlindLevel, BlindSchedule, ForcedBets, Street, TexasHoldem, Variant};
pub use sim::{
    DecisionTimeoutPolicy, DuplicateMatchConfig, DuplicateMatchupSummary, DuplicatePairOutcome,
    HuMatchOutcome, SeatStanding, SeriesResult, SimProgress, SimulationSummary, TournamentResult,
    generate_decks, run_batch, run_duplicate_gauntlet, run_duplicate_hands, run_duplicate_match,
    run_duplicate_pair, run_round_robin, run_tournament,
};
pub use state::{
    ActionRecord, BetRange, BlindKind, EngineError, GameEvent, HandSeat, HandState, LegalActions,
    PlayerAction, PlayerView, Pot, PotPayout, PublicSeatView, SeatContribution, SeatId, SeatStatus,
    Table, TableConfig, TablePhase, TableSeat, build_pots, resolve_pots,
};
pub use stats::{HandStatsTracker, HudStats, LatencySummary};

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
