//! Six distinct, fun heuristic poker bot archetypes:
//! - [`ManiacBot`] (Loose-Aggressive / LAG)
//! - [`NitBot`] (Ultra-Tight Rock)
//! - [`TrapperBot`] (Slow-Play Check-Raise Shark)
//! - [`EquitySharkBot`] (Monte Carlo Pot-Odds & Position Pro)
//! - [`PushFoldBot`] (Sit-and-Go Short-Stack Shover)
//! - [`TiltBot`] (Stateful Emotional Gambler)

use poker_engine::{Bot, HandCategory, PlayerAction, PlayerView, Street};
use rand::{Rng, RngCore};

use crate::basic::TightAggressiveBot;
use crate::helpers::{
    active_opponent_count, check_or_call, check_or_fold, choose_all_in, choose_bet_or_raise,
    current_hand_category, estimate_equity, is_scary_board, position_factor, pot_odds, pot_total,
    preflop_strength, street_aggression_count, viewer_stack,
};

/// Loose-Aggressive (LAG) maniac that builds huge pots with wide ranges and fearless bluffs.
///
/// **How it works**:
/// - Preflop: opens/3-bets any playable hand (strength ≥ 46, or even looser in late position).
/// - Postflop: bets aggressively with any pair or better, and frequently fires pot-sized bluffs
///   on scary boards (Ace-high or 3-flush boards) when opponents show weakness.
#[derive(Debug, Clone)]
pub struct ManiacBot {
    name: String,
}

impl ManiacBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Bot for ManiacBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        let pot = pot_total(view);
        let bb = view.blinds.big_blind.max(1);
        let pos = position_factor(view);
        let raises = street_aggression_count(view);

        if view.board.is_empty() {
            let strength = preflop_strength(&view.hole_cards);
            // Wide opening range, even wider from late position.
            let raise_threshold = if pos > 0.7 { 42 } else { 50 };
            if strength >= raise_threshold && raises < 3 {
                let target = (bb * 4).max(pot);
                return choose_bet_or_raise(legal, target);
            }
            if strength >= 36 {
                if let Some(call_amt) = legal.call_amount
                    && call_amt <= bb * 6
                {
                    return PlayerAction::Call;
                }
                return check_or_fold(legal);
            }
            // Occasional pure preflop steal attempt (~20%) from late position.
            if pos > 0.75 && raises == 0 && rng.random_ratio(1, 5) {
                return choose_bet_or_raise(legal, bb * 3);
            }
            return check_or_fold(legal);
        }

        let category = current_hand_category(view);
        let scary = is_scary_board(&view.board);

        match category {
            HandCategory::TwoPair
            | HandCategory::ThreeOfAKind
            | HandCategory::Straight
            | HandCategory::Flush
            | HandCategory::FullHouse
            | HandCategory::FourOfAKind
            | HandCategory::StraightFlush => {
                // Overbet for maximum pressure with strong hands.
                let target = ((pot * 5) / 4).max(bb * 2);
                choose_bet_or_raise(legal, target)
            }
            HandCategory::OnePair => {
                // Aggressively bet or raise single pairs unless facing massive re-raises.
                if raises < 2 && rng.random_ratio(3, 4) {
                    let target = ((pot * 3) / 4).max(bb);
                    choose_bet_or_raise(legal, target)
                } else if let Some(call_amt) = legal.call_amount
                    && call_amt <= pot.saturating_mul(2).max(bb * 6)
                {
                    PlayerAction::Call
                } else {
                    check_or_fold(legal)
                }
            }
            HandCategory::HighCard => {
                // High-frequency bluffing on scary boards or when checked to.
                let bluff_num = if scary { 4 } else { 2 };
                if legal.can_check && rng.random_ratio(bluff_num, 10) {
                    let target = ((pot * 3) / 4).max(bb);
                    return choose_bet_or_raise(legal, target);
                }
                // Occasional bold bluff-raise (~18%) against a single bet on scary boards.
                if !legal.can_check && scary && raises == 1 && rng.random_ratio(18, 100) {
                    let target = pot.max(bb * 3);
                    return choose_bet_or_raise(legal, target);
                }
                check_or_fold(legal)
            }
        }
    }
}

/// Ultra-tight "Rock / Nit" bot that waits patiently for premium holdings and rarely bluffs.
///
/// **How it works**:
/// - Preflop: only enters pots with top ~12% hands (`TT+`, `AQ+`, strong broadways).
/// - Postflop: value-bets Two Pair+ solidly, calls only small bets with One Pair, and folds
///   immediately to heavy aggression without a monster.
#[derive(Debug, Clone)]
pub struct NitBot {
    name: String,
}

impl NitBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Bot for NitBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, _rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        let pot = pot_total(view);
        let bb = view.blinds.big_blind.max(1);

        if view.board.is_empty() {
            let strength = preflop_strength(&view.hole_cards);
            if strength >= 82 {
                // Premium hands only: crisp 3x BB raise.
                let target = (bb * 3).max((pot * 2) / 3);
                return choose_bet_or_raise(legal, target);
            }
            if strength >= 70 {
                if legal.can_check {
                    return PlayerAction::Check;
                }
                if let Some(call_amt) = legal.call_amount
                    && call_amt <= bb * 2
                {
                    return PlayerAction::Call;
                }
                return PlayerAction::Fold;
            }
            return check_or_fold(legal);
        }

        match current_hand_category(view) {
            HandCategory::ThreeOfAKind
            | HandCategory::Straight
            | HandCategory::Flush
            | HandCategory::FullHouse
            | HandCategory::FourOfAKind
            | HandCategory::StraightFlush => {
                let target = ((pot * 3) / 4).max(bb);
                choose_bet_or_raise(legal, target)
            }
            HandCategory::TwoPair => {
                if legal.can_check {
                    choose_bet_or_raise(legal, ((pot * 2) / 3).max(bb))
                } else if let Some(call_amt) = legal.call_amount
                    && call_amt <= pot.max(bb * 4)
                {
                    PlayerAction::Call
                } else {
                    PlayerAction::Fold
                }
            }
            HandCategory::OnePair => {
                if legal.can_check {
                    PlayerAction::Check
                } else if let Some(call_amt) = legal.call_amount
                    && call_amt <= (pot / 3).max(bb)
                {
                    PlayerAction::Call
                } else {
                    PlayerAction::Fold
                }
            }
            HandCategory::HighCard => check_or_fold(legal),
        }
    }
}

/// Deceptive slow-play shark that disguises monsters on early streets and springs check-raises later.
///
/// **How it works**:
/// - Preflop: smooth-calls with `AA`/`KK`/`QQ` (strength ≥ 88) ~65% of the time to disguise strength.
/// - Flop: checks/calls with monsters (Trips+) to induce bluffs from aggressive opponents.
/// - Turn & River: springs the trap with a hefty check-raise or pot-sized value bet!
#[derive(Debug, Clone)]
pub struct TrapperBot {
    name: String,
}

impl TrapperBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl Bot for TrapperBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        let pot = pot_total(view);
        let bb = view.blinds.big_blind.max(1);
        let street = view.street.unwrap_or(Street::Preflop);
        let facing_bet = !legal.can_check && legal.call_amount.is_some();

        if view.board.is_empty() {
            let strength = preflop_strength(&view.hole_cards);
            // Smooth-call monsters preflop ~65% of the time to set a trap.
            if strength >= 88 && facing_bet && rng.random_ratio(65, 100) {
                return check_or_call(legal);
            }
            if strength >= 74 {
                return choose_bet_or_raise(legal, (bb * 3).max(pot / 2));
            }
            if strength >= 56 {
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

        let category = current_hand_category(view);
        let is_monster = matches!(
            category,
            HandCategory::ThreeOfAKind
                | HandCategory::Straight
                | HandCategory::Flush
                | HandCategory::FullHouse
                | HandCategory::FourOfAKind
                | HandCategory::StraightFlush
        );

        if is_monster {
            // On the Flop: slow-play (check to induce, or flat-call a bet) to keep opponents in.
            if street == Street::Flop {
                return check_or_call(legal);
            }
            // On Turn/River: spring the trap! Check-raise if facing a bet, or bet big if checked to.
            let target = if facing_bet {
                pot.saturating_mul(3) / 2
            } else {
                (pot * 4) / 5
            };
            return choose_bet_or_raise(legal, target.max(bb * 2));
        }

        match category {
            HandCategory::TwoPair => {
                // Slow-play Two Pair on flop ~50%, value-bet Turn/River.
                if street == Street::Flop && rng.random_ratio(1, 2) {
                    check_or_call(legal)
                } else {
                    choose_bet_or_raise(legal, ((pot * 2) / 3).max(bb))
                }
            }
            HandCategory::OnePair => {
                if legal.can_check {
                    PlayerAction::Check
                } else if let Some(call_amt) = legal.call_amount
                    && call_amt <= ((pot * 2) / 3).max(bb * 2)
                {
                    PlayerAction::Call
                } else {
                    PlayerAction::Fold
                }
            }
            _ => check_or_fold(legal),
        }
    }
}

/// Analytical pot-odds and Monte Carlo equity shark.
///
/// **How it works**:
/// - Runs a fast, seeded Monte Carlo rollout (160 samples using `evaluate_best_5`) on every
///   postflop decision against the actual number of remaining opponents, naturally capturing
///   made hands AND flush/straight draws.
/// - Compares estimated win/tie equity directly against `pot_odds`, factoring in table position
///   (`position_factor`) to size value bets, semi-bluffs, and disciplined folds.
#[derive(Debug, Clone)]
pub struct EquitySharkBot {
    name: String,
    samples: usize,
}

impl EquitySharkBot {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            samples: 160,
        }
    }
}

impl Bot for EquitySharkBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        let pot = pot_total(view);
        let bb = view.blinds.big_blind.max(1);
        let pos = position_factor(view);
        let opps = active_opponent_count(view).max(1);

        // Preflop: position-aware hand selection with fast Monte Carlo tie-breaking on close spots.
        if view.board.is_empty() {
            let strength = preflop_strength(&view.hole_cards) as f32 + pos * 8.0;
            if strength >= 76.0 {
                let target = (bb * 3).max((pot * 2) / 3);
                return choose_bet_or_raise(legal, target);
            }
            if strength >= 58.0 {
                if legal.can_check {
                    return PlayerAction::Check;
                }
                if let Some(call_amt) = legal.call_amount {
                    let odds = pot_odds(call_amt, pot);
                    let eq = estimate_equity(&view.hole_cards, &[], opps, 80, rng);
                    if eq >= odds {
                        return PlayerAction::Call;
                    }
                }
                return PlayerAction::Fold;
            }
            return check_or_fold(legal);
        }

        // Postflop: estimate true equity via seeded Monte Carlo rollouts.
        let equity = estimate_equity(&view.hole_cards, &view.board, opps, self.samples, rng);
        // Fair share against `opps` opponents is 1 / (opps + 1).
        let fair_share = 1.0 / (opps + 1) as f32;

        if let Some(call_amt) = legal.call_amount {
            let required = pot_odds(call_amt, pot);
            // Huge edge -> value raise.
            if equity >= (required + 0.22).max(0.68) {
                let target = ((pot * 3) / 4).max(call_amt.saturating_mul(2));
                return choose_bet_or_raise(legal, target.max(bb));
            }
            // Profitable call (small positional cushion in late position).
            let pos_discount = if pos > 0.7 { 0.03 } else { 0.0 };
            if equity + pos_discount >= required {
                return PlayerAction::Call;
            }
            return PlayerAction::Fold;
        }

        // Checked to us: value bet strong equity, semi-bluff decent draws in position.
        if equity >= (fair_share + 0.18).max(0.55) {
            let sizing_num = if equity >= 0.78 { 4 } else { 2 };
            let target = ((pot * sizing_num) / 5).max(bb);
            return choose_bet_or_raise(legal, target);
        }
        // Semi-bluff with reasonable draw equity (~30-45%) in late position.
        if equity >= 0.30 && pos > 0.65 && rng.random_ratio(1, 3) {
            let target = (pot / 2).max(bb);
            return choose_bet_or_raise(legal, target);
        }

        PlayerAction::Check
    }
}

/// Sit-and-Go endgame specialist that switches to a ruthless push-or-fold strategy when short-stacked.
///
/// **How it works**:
/// - When deep-stacked (> 12 BB): plays solid, disciplined TAG poker.
/// - When short-stacked (≤ 12 BB): switches to preflop push-or-fold mode — shoving all-in
///   with any pair, Ace-high, or strong broadway (widening further below 6 BB or from late position)
///   and folding weak hands to preserve fold equity.
#[derive(Debug, Clone)]
pub struct PushFoldBot {
    name: String,
    deep_strategy: TightAggressiveBot,
}

impl PushFoldBot {
    pub fn new(name: impl Into<String>) -> Self {
        let name_str = name.into();
        Self {
            deep_strategy: TightAggressiveBot::new(name_str.clone()),
            name: name_str,
        }
    }
}

impl Bot for PushFoldBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        let bb = view.blinds.big_blind.max(1);
        let stack_bb = viewer_stack(view) / bb;

        // Deep-stacked (> 12 BB): delegate to disciplined TAG strategy.
        if stack_bb > 12 {
            return self.deep_strategy.decide(view, rng);
        }

        // Short-stacked preflop: classic tournament Push-or-Fold chart.
        if view.board.is_empty() {
            let strength = preflop_strength(&view.hole_cards);
            let pos = position_factor(view);
            // Shove wider as stack shrinks and as position improves.
            let mut shove_threshold = if stack_bb <= 5 {
                44u8
            } else if stack_bb <= 8 {
                52u8
            } else {
                60u8
            };
            if pos > 0.7 {
                shove_threshold = shove_threshold.saturating_sub(6);
            }
            if strength >= shove_threshold {
                return choose_all_in(legal);
            }
            return check_or_fold(legal);
        }

        // Short-stacked postflop: shove any made pair or better, otherwise check/fold.
        if current_hand_category(view) >= HandCategory::OnePair {
            choose_all_in(legal)
        } else {
            check_or_fold(legal)
        }
    }
}

/// Stateful emotional gambler that starts calm and disciplined, but goes "on tilt" after losing pots.
///
/// **How it works**:
/// - Tracks its own stack across hands (`last_hand_number`, `peak_stack`, `tilt: 0.0..=1.0`).
/// - Losing a significant chunk of chips spikes `tilt`, making the bot progressively looser,
///   more aggressive, and prone to huge revenge bluffs / shoves.
/// - Winning chips back gradually cools the tilt meter back down toward calm TAG play.
#[derive(Debug, Clone)]
pub struct TiltBot {
    name: String,
    calm_bot: TightAggressiveBot,
    maniac_bot: ManiacBot,
    last_hand_number: u64,
    last_known_stack: Option<u64>,
    tilt: f32,
}

impl TiltBot {
    pub fn new(name: impl Into<String>) -> Self {
        let name_str = name.into();
        Self {
            calm_bot: TightAggressiveBot::new(name_str.clone()),
            maniac_bot: ManiacBot::new(name_str.clone()),
            name: name_str,
            last_hand_number: 0,
            last_known_stack: None,
            tilt: 0.0,
        }
    }

    /// Returns the bot's current tilt level in `[0.0, 1.0]` (useful for tests & analytics).
    pub fn tilt_level(&self) -> f32 {
        self.tilt
    }

    fn update_tilt(&mut self, view: &PlayerView) {
        if view.hand_number == self.last_hand_number {
            return;
        }
        let current = viewer_stack(view);
        if let Some(prev) = self.last_known_stack
            && prev > 0
        {
            if current < prev {
                // Lost chips since last hand: increase tilt proportional to the drop.
                let loss_ratio = (prev - current) as f32 / prev as f32;
                self.tilt = (self.tilt + loss_ratio * 2.2).clamp(0.0, 1.0);
            } else if current > prev {
                // Won chips: cool down!
                let gain_ratio = (current - prev) as f32 / prev as f32;
                self.tilt = (self.tilt - 0.25 - gain_ratio * 0.8).clamp(0.0, 1.0);
            } else {
                // Flat hand: gentle cool-down.
                self.tilt = (self.tilt - 0.05).clamp(0.0, 1.0);
            }
        }
        self.last_hand_number = view.hand_number;
        self.last_known_stack = Some(current);
    }
}

impl Bot for TiltBot {
    fn name(&self) -> &str {
        &self.name
    }

    fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
        let Some(legal) = view.legal_actions else {
            return PlayerAction::Check;
        };
        self.update_tilt(view);

        // Full tilt (> 0.75): occasional reckless revenge shove!
        if self.tilt > 0.75 && rng.random_ratio(1, 5) {
            return choose_all_in(legal);
        }

        // Blend between calm TAG and full Maniac according to current `tilt` probability.
        let roll: f32 = rng.random_range(0.0..1.0);
        if roll < self.tilt {
            self.maniac_bot.decide(view, rng)
        } else {
            self.calm_bot.decide(view, rng)
        }
    }

    fn on_new_match(&mut self) {
        self.last_hand_number = 0;
        self.last_known_stack = None;
        self.tilt = 0.0;
    }
}
