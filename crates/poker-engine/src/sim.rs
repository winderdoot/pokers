//! Headless Sit-and-Go tournament simulation runner.

use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::bot::Bot;
use crate::rules::Variant;
use crate::state::{EngineError, GameEvent, SeatId, Table, TableConfig, TablePhase};

/// Final placement and stack for a single seat in a completed tournament.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatStanding {
    pub seat: SeatId,
    pub name: String,
    pub finish_place: usize,
    pub final_stack: u64,
}

/// Outcome of a single headless Sit-and-Go tournament.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TournamentResult {
    pub seed: u64,
    pub winner: SeatId,
    pub hands_played: u64,
    pub standings: Vec<SeatStanding>,
}

/// Aggregated statistics across a batch of headless tournaments.
#[derive(Debug, Clone, PartialEq)]
pub struct SimulationSummary {
    pub tournaments_run: usize,
    pub total_hands: u64,
    pub wins_by_seat: Vec<usize>,
    pub average_finish_by_seat: Vec<f64>,
}

/// Runs a single seeded Sit-and-Go tournament to completion, invoking `on_event` for every [`GameEvent`].
///
/// If `max_hands` is `Some(limit)` and the tournament has not finished after `limit` hands,
/// returns `Err(EngineError::InvalidConfig(...))`.
pub fn run_tournament<V, F>(
    config: TableConfig<V>,
    bots: &mut [Box<dyn Bot>],
    seed: u64,
    max_hands: Option<u64>,
    mut on_event: F,
) -> Result<TournamentResult, EngineError>
where
    V: Variant,
    F: FnMut(&GameEvent),
{
    if bots.len() != config.player_names.len() {
        return Err(EngineError::InvalidConfig(format!(
            "bot count ({}) must match player_names count ({})",
            bots.len(),
            config.player_names.len()
        )));
    }

    let mut rng = StdRng::seed_from_u64(seed);
    let mut table = Table::new(config)?;

    loop {
        match table.phase() {
            TablePhase::Finished { winner } => {
                let mut standings: Vec<SeatStanding> = table
                    .seats()
                    .iter()
                    .map(|s| SeatStanding {
                        seat: s.seat,
                        name: s.name.clone(),
                        finish_place: s.finish_place.unwrap_or(table.seats().len()),
                        final_stack: s.stack,
                    })
                    .collect();
                standings.sort_by_key(|s| s.finish_place);

                return Ok(TournamentResult {
                    seed,
                    winner,
                    hands_played: table.hand_number(),
                    standings,
                });
            }
            TablePhase::BetweenHands => {
                if let Some(limit) = max_hands
                    && table.hand_number() >= limit
                {
                    return Err(EngineError::InvalidConfig(format!(
                        "tournament exceeded max_hands limit ({limit})"
                    )));
                }
                let events = table.start_hand(&mut rng)?;
                for ev in &events {
                    on_event(ev);
                }
            }
            TablePhase::AwaitingAction(seat) => {
                let view = table.player_view(seat);
                let action = bots[seat].decide(&view, &mut rng);
                let events = table.apply_action(seat, action)?;
                for ev in &events {
                    on_event(ev);
                }
            }
        }
    }
}

/// Runs a batch of `count` seeded Sit-and-Go tournaments (`base_seed..base_seed + count`)
/// and aggregates win counts and average finish placements per seat.
pub fn run_batch<V, C, B>(
    base_seed: u64,
    count: usize,
    mut make_config: C,
    mut make_bots: B,
) -> Result<SimulationSummary, EngineError>
where
    V: Variant,
    C: FnMut(usize) -> TableConfig<V>,
    B: FnMut(usize) -> Vec<Box<dyn Bot>>,
{
    if count == 0 {
        return Ok(SimulationSummary {
            tournaments_run: 0,
            total_hands: 0,
            wins_by_seat: Vec::new(),
            average_finish_by_seat: Vec::new(),
        });
    }

    let mut wins_by_seat: Vec<usize> = Vec::new();
    let mut finish_sum_by_seat: Vec<usize> = Vec::new();
    let mut total_hands = 0u64;

    for i in 0..count {
        let config = make_config(i);
        let seat_count = config.player_names.len();
        if wins_by_seat.is_empty() {
            wins_by_seat.resize(seat_count, 0);
            finish_sum_by_seat.resize(seat_count, 0);
        }

        let mut bots = make_bots(i);
        let result = run_tournament(config, &mut bots, base_seed + i as u64, Some(10_000), |_| {})?;
        total_hands += result.hands_played;
        wins_by_seat[result.winner] += 1;
        for standing in &result.standings {
            finish_sum_by_seat[standing.seat] += standing.finish_place;
        }
    }

    let average_finish_by_seat = finish_sum_by_seat
        .into_iter()
        .map(|sum| sum as f64 / count as f64)
        .collect();

    Ok(SimulationSummary {
        tournaments_run: count,
        total_hands,
        wins_by_seat,
        average_finish_by_seat,
    })
}

#[cfg(test)]
mod tests {
    use rand::{Rng, RngCore};

    use super::*;
    use crate::rules::{BlindLevel, BlindSchedule, ForcedBets, TexasHoldem};
    use crate::state::{PlayerAction, PlayerView};

    struct TestCallBot(&'static str);
    impl Bot for TestCallBot {
        fn name(&self) -> &str {
            self.0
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

    struct TestRandomBot(&'static str);
    impl Bot for TestRandomBot {
        fn name(&self) -> &str {
            self.0
        }
        fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
            let Some(legal) = view.legal_actions else {
                return PlayerAction::Check;
            };
            let mut choices = Vec::with_capacity(5);
            if legal.can_fold {
                choices.push(PlayerAction::Fold);
            }
            if legal.can_check {
                choices.push(PlayerAction::Check);
            }
            if legal.call_amount.is_some() {
                choices.push(PlayerAction::Call);
            }
            if let Some(r) = legal.bet_range {
                choices.push(PlayerAction::Bet(rng.random_range(r.min..=r.max)));
            }
            if let Some(r) = legal.raise_range {
                choices.push(PlayerAction::Raise(rng.random_range(r.min..=r.max)));
            }
            choices[rng.random_range(0..choices.len())]
        }
    }

    fn turbo_schedule() -> BlindSchedule {
        BlindSchedule::new(vec![
            BlindLevel {
                hands_per_level: Some(10),
                forced_bets: ForcedBets::blinds(10, 20),
            },
            BlindLevel {
                hands_per_level: Some(10),
                forced_bets: ForcedBets::with_ante(25, 50, 5),
            },
            BlindLevel {
                hands_per_level: Some(10),
                forced_bets: ForcedBets::with_ante(50, 100, 15),
            },
            BlindLevel {
                hands_per_level: None,
                forced_bets: ForcedBets::with_ante(100, 200, 25),
            },
        ])
    }

    fn six_max_config() -> TableConfig<TexasHoldem> {
        TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec![
                "TAG-1".into(),
                "TAG-2".into(),
                "Caller-1".into(),
                "Caller-2".into(),
                "Random-1".into(),
                "Random-2".into(),
            ],
            starting_stack: 500,
            blind_schedule: turbo_schedule(),
        }
    }

    fn six_max_bots() -> Vec<Box<dyn Bot>> {
        vec![
            Box::new(TestRandomBot("Rand-1")),
            Box::new(TestRandomBot("Rand-2")),
            Box::new(TestCallBot("Caller-1")),
            Box::new(TestCallBot("Caller-2")),
            Box::new(TestRandomBot("Rand-3")),
            Box::new(TestRandomBot("Rand-4")),
        ]
    }

    #[test]
    fn tournament_is_fully_deterministic_for_a_given_seed() {
        let mut events_a = Vec::new();
        let mut bots_a = six_max_bots();
        let res_a = run_tournament(six_max_config(), &mut bots_a, 42, Some(5_000), |e| {
            events_a.push(e.clone());
        })
        .expect("tournament a");

        let mut events_b = Vec::new();
        let mut bots_b = six_max_bots();
        let res_b = run_tournament(six_max_config(), &mut bots_b, 42, Some(5_000), |e| {
            events_b.push(e.clone());
        })
        .expect("tournament b");

        assert_eq!(res_a, res_b);
        assert_eq!(events_a, events_b);
    }

    #[test]
    fn chip_conservation_holds_after_every_hand_across_hundreds_of_tournaments() {
        let tournament_count = 200;
        let seat_count = 6;
        let starting_stack = 500u64;
        let expected_total = starting_stack * seat_count as u64;

        for seed in 0..tournament_count {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut table = Table::new(six_max_config()).expect("table");
            let mut bots = six_max_bots();

            loop {
                match table.phase() {
                    TablePhase::Finished { winner } => {
                        assert_eq!(table.seats()[winner].stack, expected_total);
                        let mut places: Vec<usize> = table
                            .seats()
                            .iter()
                            .map(|s| s.finish_place.expect("all seats have finish_place"))
                            .collect();
                        places.sort_unstable();
                        assert_eq!(places, vec![1, 2, 3, 4, 5, 6]);
                        break;
                    }
                    TablePhase::BetweenHands => {
                        let sum: u64 = table.seats().iter().map(|s| s.stack).sum();
                        assert_eq!(sum, expected_total, "chip leak on seed {seed}");
                        table.start_hand(&mut rng).expect("start hand");
                    }
                    TablePhase::AwaitingAction(seat) => {
                        let view = table.player_view(seat);
                        let action = bots[seat].decide(&view, &mut rng);
                        table
                            .apply_action(seat, action)
                            .expect("bot must produce legal action");
                    }
                }
            }
        }
    }

    #[test]
    fn batch_simulation_aggregates_wins_and_placements() {
        let summary = run_batch(1000, 50, |_| six_max_config(), |_| six_max_bots())
            .expect("batch run");

        assert_eq!(summary.tournaments_run, 50);
        assert!(summary.total_hands >= 50);
        assert_eq!(summary.wins_by_seat.iter().sum::<usize>(), 50);
        // Average of all 6 players' average finish placements must equal (1+2+3+4+5+6)/6 = 3.5.
        let mean_avg_finish: f64 = summary.average_finish_by_seat.iter().sum::<f64>() / 6.0;
        assert!((mean_avg_finish - 3.5).abs() < 1e-9);
    }
}
