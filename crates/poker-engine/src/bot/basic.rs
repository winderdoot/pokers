//! Simple built-in poker bots for local play, testing, and simulation baselines.

use rand::{Rng, RngCore};

use crate::bot::Bot;
use crate::cards::Card;
use crate::eval::{HandCategory, evaluate_best_5};
use crate::state::{LegalActions, PlayerAction, PlayerView};

/// Picks uniformly at random among legal actions and legal bet/raise sizes.
///
/// Useful both as an unpredictable casual opponent and as a fuzzer for engine invariants.
#[derive(Debug, Clone)]
pub struct RandomBot {
    name: String,
}

impl RandomBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Bot for RandomBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };

        let mut options = Vec::with_capacity(4);
        if legal.can_fold {
            options.push(ActionKind::Fold);
        }
        if legal.can_check {
            options.push(ActionKind::Check);
        }
        if legal.call_amount.is_some() {
            options.push(ActionKind::Call);
        }
        if legal.bet_range.is_some() {
            options.push(ActionKind::Bet);
        }
        if legal.raise_range.is_some() {
            options.push(ActionKind::Raise);
        }

        let chosen = options[rng.random_range(0..options.len())];
        match chosen {
            ActionKind::Fold => PlayerAction::Fold,
            ActionKind::Check => PlayerAction::Check,
            ActionKind::Call => PlayerAction::Call,
            ActionKind::Bet => {
                let r = legal.bet_range.expect("bet_range present");
                PlayerAction::Bet(rng.random_range(r.min..=r.max))
            }
            ActionKind::Raise => {
                let r = legal.raise_range.expect("raise_range present");
                PlayerAction::Raise(rng.random_range(r.min..=r.max))
            }
        }
    }
}

#[derive(Clone, Copy)]
enum ActionKind {
    Fold,
    Check,
    Call,
    Bet,
    Raise,
}

/// Passive baseline bot that always checks when free and calls any bet.
#[derive(Debug, Clone)]
pub struct CallingStationBot {
    name: String,
}

impl CallingStationBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Bot for CallingStationBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, _rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        if legal.can_check {
            PlayerAction::Check
        } else if legal.call_amount.is_some() {
            PlayerAction::Call
        } else {
            PlayerAction::Fold
        }
    }
}

/// Simple heuristic tight-aggressive (TAG) bot.
///
/// Plays selective starting hands aggressively preflop and value-bets made hands
/// postflop using the engine's 5-card evaluator.
#[derive(Debug, Clone)]
pub struct TightAggressiveBot {
    name: String,
}

impl TightAggressiveBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    fn preflop_strength(hole: &[Card]) -> u8 {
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
        // Broadways (both T+) get a bump.
        if r2 >= 10 {
            score += 8;
        }
        score.min(95)
    }

    fn choose_value_bet(legal: LegalActions, target: u64) -> PlayerAction {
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
}

impl Bot for TightAggressiveBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };

        let pot_total: u64 = view.pots.iter().map(|p| p.amount).sum();
        let bb = view.blinds.big_blind.max(1);

        // Preflop decision based on starting hand score.
        if view.board.is_empty() {
            let strength = Self::preflop_strength(&view.hole_cards);
            if strength >= 72 {
                // Strong hand: raise ~3x BB (or 2/3 pot).
                let target = (bb * 3).max((pot_total * 2) / 3);
                return Self::choose_value_bet(legal, target);
            }
            if strength >= 55 {
                if legal.can_check {
                    return PlayerAction::Check;
                }
                if let Some(call_amt) = legal.call_amount
                    && call_amt <= bb * 4
                {
                    return PlayerAction::Call;
                }
                return PlayerAction::Fold;
            }
            return if legal.can_check {
                PlayerAction::Check
            } else {
                PlayerAction::Fold
            };
        }

        // Postflop decision based on made hand category.
        let mut combined = Vec::with_capacity(view.hole_cards.len() + view.board.len());
        combined.extend_from_slice(&view.hole_cards);
        combined.extend_from_slice(&view.board);

        let category = evaluate_best_5(&combined)
            .map(|r| r.category())
            .unwrap_or(HandCategory::HighCard);

        match category {
            HandCategory::TwoPair
            | HandCategory::ThreeOfAKind
            | HandCategory::Straight
            | HandCategory::Flush
            | HandCategory::FullHouse
            | HandCategory::FourOfAKind
            | HandCategory::StraightFlush => {
                // Strong made hand: value bet/raise ~2/3 pot.
                let target = ((pot_total * 2) / 3).max(bb);
                Self::choose_value_bet(legal, target)
            }
            HandCategory::OnePair => {
                if legal.can_check {
                    // Bet half-pot ~40% of the time, otherwise check.
                    if rng.random_ratio(2, 5)
                        && let Some(r) = legal.bet_range
                    {
                        let target = (pot_total / 2).max(bb);
                        return PlayerAction::Bet(target.clamp(r.min, r.max));
                    }
                    PlayerAction::Check
                } else if let Some(call_amt) = legal.call_amount
                    && call_amt <= pot_total.max(bb * 3)
                {
                    PlayerAction::Call
                } else {
                    PlayerAction::Fold
                }
            }
            HandCategory::HighCard => {
                if legal.can_check {
                    // Occasional small bluff (~10%) when checked to.
                    if rng.random_ratio(1, 10)
                        && let Some(r) = legal.bet_range
                    {
                        let target = (pot_total / 2).max(bb);
                        return PlayerAction::Bet(target.clamp(r.min, r.max));
                    }
                    PlayerAction::Check
                } else {
                    PlayerAction::Fold
                }
            }
        }
    }
}
