//! Baseline built-in poker bots moved from `poker-engine`:
//! [`RandomBot`], [`CallingStationBot`], and [`TightAggressiveBot`].

use poker_engine::{Bot, HandCategory, PlayerAction, PlayerView};
use rand::{Rng, RngCore};

use crate::helpers::{
    check_or_call, check_or_fold, choose_bet_or_raise, current_hand_category, pot_total,
    preflop_strength,
};

/// Picks uniformly at random among all legal actions and legal bet/raise sizes.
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

        let mut options = Vec::with_capacity(5);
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

        match options[rng.random_range(0..options.len())] {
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

/// Passive baseline bot that always checks when free and calls any bet, never raising.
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
        check_or_call(legal)
    }
}

/// Disciplined tight-aggressive (TAG) baseline bot.
///
/// Plays selective starting hands aggressively preflop (3x BB raises with strong hands,
/// calling reasonable opens with medium hands) and value-bets Two Pair or better postflop
/// while occasionally firing small bluffs when checked to.
#[derive(Debug, Clone)]
pub struct TightAggressiveBot {
    name: String,
}

impl TightAggressiveBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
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

        let pot = pot_total(view);
        let bb = view.blinds.big_blind.max(1);

        // Preflop: raise premium hands, call modest opens with playable hands, fold junk.
        if view.board.is_empty() {
            let strength = preflop_strength(&view.hole_cards);
            if strength >= 72 {
                let target = (bb * 3).max((pot * 2) / 3);
                return choose_bet_or_raise(legal, target);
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
            return check_or_fold(legal);
        }

        // Postflop: value-bet Two Pair+, mix bets/checks with One Pair, rare bluff with High Card.
        match current_hand_category(view) {
            HandCategory::TwoPair
            | HandCategory::ThreeOfAKind
            | HandCategory::Straight
            | HandCategory::Flush
            | HandCategory::FullHouse
            | HandCategory::FourOfAKind
            | HandCategory::StraightFlush => {
                let target = ((pot * 2) / 3).max(bb);
                choose_bet_or_raise(legal, target)
            }
            HandCategory::OnePair => {
                if legal.can_check {
                    if rng.random_ratio(2, 5)
                        && let Some(r) = legal.bet_range
                    {
                        let target = (pot / 2).max(bb);
                        return PlayerAction::Bet(target.clamp(r.min, r.max));
                    }
                    PlayerAction::Check
                } else if let Some(call_amt) = legal.call_amount
                    && call_amt <= pot.max(bb * 3)
                {
                    PlayerAction::Call
                } else {
                    PlayerAction::Fold
                }
            }
            HandCategory::HighCard => {
                if legal.can_check {
                    if rng.random_ratio(1, 10)
                        && let Some(r) = legal.bet_range
                    {
                        let target = (pot / 2).max(bb);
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
