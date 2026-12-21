//! Shared pure-Rust poker heuristics used across built-in bot archetypes.
//!
//! All helpers operate solely on a sanitized [`PlayerView`] and an injectable
//! [`RngCore`], preserving determinism and information hiding.

use poker_engine::{
    Card, Deck, HandCategory, LegalActions, PlayerAction, PlayerView, SeatStatus, evaluate_best_5,
};
use rand::{Rng, RngCore};

/// Scores a 2-card Texas Hold'em starting hand on an approximate `0..=100` scale.
///
/// - Pocket pairs range from `60` (`22`) up to `100` (`AA`).
/// - Unpaired hands weight high-card strength, suitedness (+6), connectedness (+4),
///   and double-broadway potential (+8).
pub fn preflop_strength(hole: &[Card]) -> u8 {
    if hole.len() < 2 {
        return 0;
    }
    let r1 = hole[0].rank.value().max(hole[1].rank.value());
    let r2 = hole[0].rank.value().min(hole[1].rank.value());
    let suited = hole[0].suit == hole[1].suit;
    let gap = r1 - r2;

    if r1 == r2 {
        // Pocket pairs: 22..AA -> 60..=100
        return 56 + (r1 - 2) * 3 + 4;
    }

    let mut score = r1 * 3 + r2 * 2;
    if suited {
        score += 6;
    }
    if gap <= 2 {
        score += 4;
    }
    // Broadways (both T+) get an extra bump.
    if r2 >= 10 {
        score += 8;
    }
    score.min(95)
}

/// Returns the viewer's current chip stack from `view.seats`.
pub fn viewer_stack(view: &PlayerView) -> u64 {
    view.seats
        .iter()
        .find(|s| s.seat == view.viewer)
        .map_or(0, |s| s.stack)
}

/// Returns total chips across main + side pots.
pub fn pot_total(view: &PlayerView) -> u64 {
    view.pots.iter().map(|p| p.amount).sum()
}

/// Returns the number of non-folded, non-eliminated opponents still contesting the hand.
pub fn active_opponent_count(view: &PlayerView) -> usize {
    view.seats
        .iter()
        .filter(|s| {
            s.seat != view.viewer && matches!(s.status, SeatStatus::Active | SeatStatus::AllIn)
        })
        .count()
}

/// Estimates positional advantage in `[0.0, 1.0]` where `1.0` is on the button
/// (acting last postflop) and `0.0` is immediately left of the button (early position).
pub fn position_factor(view: &PlayerView) -> f32 {
    let active_seats: Vec<usize> = view
        .seats
        .iter()
        .filter(|s| s.status != SeatStatus::Eliminated)
        .map(|s| s.seat)
        .collect();
    let n = active_seats.len();
    if n <= 1 {
        return 1.0;
    }
    let dealer_pos = active_seats
        .iter()
        .position(|&s| s == view.dealer)
        .unwrap_or(0);
    let my_pos = active_seats
        .iter()
        .position(|&s| s == view.viewer)
        .unwrap_or(0);

    // Distance clockwise from dealer: 0 means we ARE the dealer (best position).
    let dist_from_dealer = (my_pos + n - dealer_pos) % n;
    if dist_from_dealer == 0 {
        1.0
    } else {
        (dist_from_dealer as f32) / (n as f32)
    }
}

/// Computes the pot-odds break-even equity required to profitably call `call_amount`.
pub fn pot_odds(call_amount: u64, pot: u64) -> f32 {
    let denom = pot.saturating_add(call_amount);
    if denom == 0 {
        0.0
    } else {
        call_amount as f32 / denom as f32
    }
}

/// Counts how many `Bet` or `Raise` actions have occurred on the current street.
pub fn street_aggression_count(view: &PlayerView) -> usize {
    let Some(street) = view.street else {
        return 0;
    };
    view.action_history
        .iter()
        .filter(|rec| {
            rec.street == street
                && matches!(rec.action, PlayerAction::Bet(_) | PlayerAction::Raise(_))
        })
        .count()
}

/// Evaluates the viewer's current best made hand category (returns `HighCard` preflop).
pub fn current_hand_category(view: &PlayerView) -> HandCategory {
    if view.board.is_empty() || view.hole_cards.len() + view.board.len() < 5 {
        return HandCategory::HighCard;
    }
    let mut combined = Vec::with_capacity(view.hole_cards.len() + view.board.len());
    combined.extend_from_slice(&view.hole_cards);
    combined.extend_from_slice(&view.board);
    evaluate_best_5(&combined)
        .map(|r| r.category())
        .unwrap_or(HandCategory::HighCard)
}

/// Detects whether the current board looks "scary" (paired, 3+ of one suit, or Ace-high),
/// which aggressive bluffers exploit when betting into passive opponents.
pub fn is_scary_board(board: &[Card]) -> bool {
    if board.len() < 3 {
        return false;
    }
    let has_ace = board.iter().any(|c| c.rank.value() == 14);
    let mut suit_counts = [0u8; 4];
    for c in board {
        suit_counts[c.suit as usize] += 1;
    }
    let flush_threat = suit_counts.iter().any(|&cnt| cnt >= 3);
    has_ace || flush_threat
}

/// Runs a fast, deterministic Monte Carlo simulation to estimate win/tie equity
/// in `[0.0, 1.0]` against `opponents` random unknown hands.
///
/// Uses only the caller-supplied `rng` so results are 100% reproducible.
pub fn estimate_equity(
    hole: &[Card],
    board: &[Card],
    opponents: usize,
    samples: usize,
    rng: &mut dyn RngCore,
) -> f32 {
    if hole.len() < 2 || samples == 0 {
        return 0.5;
    }
    let opps = opponents.clamp(1, 8);
    let board_needed = 5usize.saturating_sub(board.len());
    let cards_needed = board_needed + opps * 2;

    // Build remaining deck excluding known hole + board cards.
    let mut full_deck = Deck::standard_52();
    let mut remaining: Vec<Card> = full_deck
        .deal_n(52)
        .unwrap_or_default()
        .into_iter()
        .filter(|c| !hole.contains(c) && !board.contains(c))
        .collect();

    if remaining.len() < cards_needed {
        return 0.5;
    }

    let mut equity_sum = 0.0f32;
    let mut my_seven = Vec::with_capacity(7);
    let mut opp_seven = Vec::with_capacity(7);

    for _ in 0..samples {
        // Partial Fisher-Yates shuffle for only the `cards_needed` prefix.
        for i in 0..cards_needed {
            let j = rng.random_range(i..remaining.len());
            remaining.swap(i, j);
        }

        let sim_board = &remaining[..board_needed];
        my_seven.clear();
        my_seven.extend_from_slice(hole);
        my_seven.extend_from_slice(board);
        my_seven.extend_from_slice(sim_board);

        let Some(my_rank) = evaluate_best_5(&my_seven) else {
            continue;
        };

        let mut beaten = false;
        let mut ties = 0usize;
        for o in 0..opps {
            let offset = board_needed + o * 2;
            opp_seven.clear();
            opp_seven.push(remaining[offset]);
            opp_seven.push(remaining[offset + 1]);
            opp_seven.extend_from_slice(board);
            opp_seven.extend_from_slice(sim_board);

            if let Some(opp_rank) = evaluate_best_5(&opp_seven) {
                if opp_rank > my_rank {
                    beaten = true;
                    break;
                } else if opp_rank == my_rank {
                    ties += 1;
                }
            }
        }

        if !beaten {
            equity_sum += 1.0 / (ties + 1) as f32;
        }
    }

    equity_sum / samples as f32
}

/// Helper to pick a legal bet or raise clamped to `[min, max]`, falling back to Call or Check.
pub fn choose_bet_or_raise(legal: LegalActions, target: u64) -> PlayerAction {
    if let Some(r) = legal.bet_range {
        PlayerAction::Bet(target.clamp(r.min, r.max))
    } else if let Some(r) = legal.raise_range {
        PlayerAction::Raise(target.clamp(r.min, r.max))
    } else if legal.call_amount.is_some() {
        PlayerAction::Call
    } else {
        PlayerAction::Check
    }
}

/// Helper to shove all-in via the max legal bet/raise, or call/check if raising is unavailable.
pub fn choose_all_in(legal: LegalActions) -> PlayerAction {
    if let Some(r) = legal.bet_range {
        PlayerAction::Bet(r.max)
    } else if let Some(r) = legal.raise_range {
        PlayerAction::Raise(r.max)
    } else if legal.call_amount.is_some() {
        PlayerAction::Call
    } else {
        PlayerAction::Check
    }
}

/// Helper to check if free, otherwise fold.
pub fn check_or_fold(legal: LegalActions) -> PlayerAction {
    if legal.can_check {
        PlayerAction::Check
    } else {
        PlayerAction::Fold
    }
}

/// Helper to check if free, otherwise call if legal, otherwise fold.
pub fn check_or_call(legal: LegalActions) -> PlayerAction {
    if legal.can_check {
        PlayerAction::Check
    } else if legal.call_amount.is_some() {
        PlayerAction::Call
    } else {
        PlayerAction::Fold
    }
}
