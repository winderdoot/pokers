//! Event-driven poker HUD statistics and decision latency summaries.

use crate::rules::Street;
use crate::state::{GameEvent, PlayerAction, SeatId};

/// Latency percentile summary measured in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LatencySummary {
    pub samples: usize,
    pub p50_us: u64,
    pub p95_us: u64,
    pub p99_us: u64,
    pub max_us: u64,
}

impl LatencySummary {
    /// Computes percentile statistics from raw latency samples in microseconds.
    pub fn from_samples(mut samples: Vec<u64>) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        samples.sort_unstable();
        let n = samples.len();
        let pct = |p: usize| -> u64 {
            let idx = ((n - 1) * p) / 100;
            samples[idx]
        };
        Self {
            samples: n,
            p50_us: pct(50),
            p95_us: pct(95),
            p99_us: pct(99),
            max_us: samples[n - 1],
        }
    }

    pub fn p50_ms(&self) -> f64 {
        self.p50_us as f64 / 1_000.0
    }

    pub fn p95_ms(&self) -> f64 {
        self.p95_us as f64 / 1_000.0
    }

    pub fn p99_ms(&self) -> f64 {
        self.p99_us as f64 / 1_000.0
    }

    pub fn max_ms(&self) -> f64 {
        self.max_us as f64 / 1_000.0
    }
}

/// Accumulated playstyle statistics for a single bot across hands/matches.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HudStats {
    pub hands_played: u64,
    pub vpip_hands: u64,
    pub pfr_hands: u64,
    pub bets_and_raises: u64,
    pub calls: u64,
    pub wtsd_hands: u64,
    pub wsd_hands: u64,
    pub fold_to_bet_opps: u64,
    pub fold_to_bet_count: u64,
    pub timeouts: u64,
    pub max_consecutive_timeouts: u32,
}

impl HudStats {
    /// Merges another [`HudStats`] accumulator into `self`.
    pub fn merge(&mut self, other: &HudStats) {
        self.hands_played += other.hands_played;
        self.vpip_hands += other.vpip_hands;
        self.pfr_hands += other.pfr_hands;
        self.bets_and_raises += other.bets_and_raises;
        self.calls += other.calls;
        self.wtsd_hands += other.wtsd_hands;
        self.wsd_hands += other.wsd_hands;
        self.fold_to_bet_opps += other.fold_to_bet_opps;
        self.fold_to_bet_count += other.fold_to_bet_count;
        self.timeouts += other.timeouts;
        self.max_consecutive_timeouts = self
            .max_consecutive_timeouts
            .max(other.max_consecutive_timeouts);
    }

    pub fn vpip_pct(&self) -> f64 {
        ratio_pct(self.vpip_hands, self.hands_played)
    }

    pub fn pfr_pct(&self) -> f64 {
        ratio_pct(self.pfr_hands, self.hands_played)
    }

    pub fn aggression_factor(&self) -> f64 {
        if self.calls == 0 {
            self.bets_and_raises as f64
        } else {
            self.bets_and_raises as f64 / self.calls as f64
        }
    }

    pub fn wtsd_pct(&self) -> f64 {
        ratio_pct(self.wtsd_hands, self.hands_played)
    }

    pub fn wsd_pct(&self) -> f64 {
        ratio_pct(self.wsd_hands, self.wtsd_hands)
    }

    pub fn fold_to_bet_pct(&self) -> f64 {
        ratio_pct(self.fold_to_bet_count, self.fold_to_bet_opps)
    }
}

fn ratio_pct(num: u64, den: u64) -> f64 {
    if den == 0 {
        0.0
    } else {
        (num as f64 * 100.0) / den as f64
    }
}

/// Stateful per-seat HUD tracker updated directly from a table's [`GameEvent`] stream.
#[derive(Debug, Clone)]
pub struct HandStatsTracker {
    stats: Vec<HudStats>,
    street: Street,
    facing_bet_this_street: bool,
    vpip_this_hand: Vec<bool>,
    pfr_this_hand: Vec<bool>,
    dealt_this_hand: Vec<bool>,
    revealed_this_hand: Vec<bool>,
    won_pot_this_hand: Vec<bool>,
}

impl HandStatsTracker {
    /// Creates a new tracker for `seat_count` seats.
    pub fn new(seat_count: usize) -> Self {
        Self {
            stats: vec![HudStats::default(); seat_count],
            street: Street::Preflop,
            facing_bet_this_street: false,
            vpip_this_hand: vec![false; seat_count],
            pfr_this_hand: vec![false; seat_count],
            dealt_this_hand: vec![false; seat_count],
            revealed_this_hand: vec![false; seat_count],
            won_pot_this_hand: vec![false; seat_count],
        }
    }

    /// Consumes a single [`GameEvent`] and updates per-seat HUD metrics.
    pub fn record_event(&mut self, event: &GameEvent) {
        match event {
            GameEvent::HandStarted { .. } => {
                self.street = Street::Preflop;
                // Preflop starts with blinds already posted, so any non-check faces a bet.
                self.facing_bet_this_street = true;
                self.vpip_this_hand.fill(false);
                self.pfr_this_hand.fill(false);
                self.dealt_this_hand.fill(false);
                self.revealed_this_hand.fill(false);
                self.won_pot_this_hand.fill(false);
            }
            GameEvent::HoleCardsDealt { seat, .. } => {
                if let Some(flag) = self.dealt_this_hand.get_mut(*seat) {
                    *flag = true;
                }
            }
            GameEvent::StreetDealt { street, .. } => {
                self.street = *street;
                self.facing_bet_this_street = false;
            }
            GameEvent::ActionTaken { seat, action, .. } => {
                let Some(s) = self.stats.get_mut(*seat) else {
                    return;
                };
                if self.facing_bet_this_street
                    && matches!(
                        action,
                        PlayerAction::Fold | PlayerAction::Call | PlayerAction::Raise(_)
                    )
                {
                    s.fold_to_bet_opps += 1;
                    if *action == PlayerAction::Fold {
                        s.fold_to_bet_count += 1;
                    }
                }
                match action {
                    PlayerAction::Call => {
                        s.calls += 1;
                        if self.street == Street::Preflop {
                            self.vpip_this_hand[*seat] = true;
                        }
                    }
                    PlayerAction::Bet(_) | PlayerAction::Raise(_) => {
                        s.bets_and_raises += 1;
                        self.facing_bet_this_street = true;
                        if self.street == Street::Preflop {
                            self.vpip_this_hand[*seat] = true;
                            self.pfr_this_hand[*seat] = true;
                        }
                    }
                    PlayerAction::Fold | PlayerAction::Check => {}
                }
            }
            GameEvent::ShowdownRevealed { seat, .. } => {
                if let Some(flag) = self.revealed_this_hand.get_mut(*seat) {
                    *flag = true;
                }
            }
            GameEvent::PotAwarded { awards, .. } => {
                for &(seat, amt) in awards {
                    if amt > 0
                        && let Some(flag) = self.won_pot_this_hand.get_mut(seat)
                    {
                        *flag = true;
                    }
                }
            }
            GameEvent::HandEnded { .. } => {
                for seat in 0..self.stats.len() {
                    if !self.dealt_this_hand[seat] {
                        continue;
                    }
                    let s = &mut self.stats[seat];
                    s.hands_played += 1;
                    if self.vpip_this_hand[seat] {
                        s.vpip_hands += 1;
                    }
                    if self.pfr_this_hand[seat] {
                        s.pfr_hands += 1;
                    }
                    if self.revealed_this_hand[seat] {
                        s.wtsd_hands += 1;
                        if self.won_pot_this_hand[seat] {
                            s.wsd_hands += 1;
                        }
                    }
                }
            }
            GameEvent::BlindPosted { .. }
            | GameEvent::PlayerEliminated { .. }
            | GameEvent::TournamentEnded { .. } => {}
        }
    }

    pub fn stats_for(&self, seat: SeatId) -> Option<&HudStats> {
        self.stats.get(seat)
    }

    pub fn into_stats(self) -> Vec<HudStats> {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{Card, Rank, Suit};
    use crate::eval::HandRank;
    use crate::rules::ForcedBets;

    #[test]
    fn latency_summary_computes_percentiles() {
        let samples: Vec<u64> = (1..=100).collect();
        let s = LatencySummary::from_samples(samples);
        assert_eq!(s.samples, 100);
        assert_eq!(s.p50_us, 50);
        assert_eq!(s.p95_us, 95);
        assert_eq!(s.p99_us, 99);
        assert_eq!(s.max_us, 100);
    }

    #[test]
    fn hand_stats_tracker_counts_vpip_pfr_wtsd_and_wsd() {
        let mut tracker = HandStatsTracker::new(2);
        let events = [
            GameEvent::HandStarted {
                hand_number: 1,
                dealer: 0,
                blinds: ForcedBets::blinds(50, 100),
            },
            GameEvent::HoleCardsDealt { seat: 0, count: 2 },
            GameEvent::HoleCardsDealt { seat: 1, count: 2 },
            GameEvent::ActionTaken {
                seat: 0,
                action: PlayerAction::Raise(250),
                chips_committed: 200,
                is_all_in: false,
            },
            GameEvent::ActionTaken {
                seat: 1,
                action: PlayerAction::Call,
                chips_committed: 150,
                is_all_in: false,
            },
            GameEvent::StreetDealt {
                street: Street::Flop,
                cards: vec![Card::new(Rank::Ace, Suit::Spades)],
            },
            GameEvent::ShowdownRevealed {
                seat: 0,
                hole_cards: vec![],
                hand_rank: HandRank::new(crate::eval::HandCategory::OnePair, [14, 0, 0, 0, 0]),
                best_five: [Card::new(Rank::Ace, Suit::Spades); 5],
            },
            GameEvent::ShowdownRevealed {
                seat: 1,
                hole_cards: vec![],
                hand_rank: HandRank::new(crate::eval::HandCategory::HighCard, [13, 0, 0, 0, 0]),
                best_five: [Card::new(Rank::Ace, Suit::Spades); 5],
            },
            GameEvent::PotAwarded {
                pot_index: 0,
                amount: 500,
                awards: vec![(0, 500)],
            },
            GameEvent::HandEnded { hand_number: 1 },
        ];
        for ev in &events {
            tracker.record_event(ev);
        }

        let s0 = tracker.stats_for(0).unwrap();
        assert_eq!(s0.hands_played, 1);
        assert_eq!(s0.vpip_hands, 1);
        assert_eq!(s0.pfr_hands, 1);
        assert_eq!(s0.wtsd_hands, 1);
        assert_eq!(s0.wsd_hands, 1);

        let s1 = tracker.stats_for(1).unwrap();
        assert_eq!(s1.hands_played, 1);
        assert_eq!(s1.vpip_hands, 1);
        assert_eq!(s1.pfr_hands, 0);
        assert_eq!(s1.wtsd_hands, 1);
        assert_eq!(s1.wsd_hands, 0);
    }
}
