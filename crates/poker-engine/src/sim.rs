//! Headless Sit-and-Go and duplicate-deal Heads-Up simulation runners.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::bot::Bot;
use crate::cards::Deck;
use crate::rules::{BlindSchedule, TexasHoldem, Variant};
use crate::state::{
    EngineError, GameEvent, PlayerAction, PlayerView, SeatId, Table, TableConfig, TablePhase,
};
use crate::stats::{HandStatsTracker, HudStats, LatencySummary};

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

/// Optional per-decision timeout simulation policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DecisionTimeoutPolicy {
    /// Time budget passed to [`Bot::decide_with_budget`] and checked against wall-clock time.
    pub limit: Option<Duration>,
    /// Number of consecutive overruns before forfeiting the match (0 disables forfeits).
    pub max_consecutive_timeouts: u32,
}

/// Progress snapshot emitted during long-running duplicate simulations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimProgress {
    pub completed: usize,
    pub total: usize,
    pub hands_played: u64,
}

/// Outcome of a single Heads-Up freezeout game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuMatchOutcome {
    /// Winning seat (`0` or `1`), or `None` on an exact-stack draw at `max_hands`.
    pub winner: Option<SeatId>,
    pub hands_played: u64,
    pub hit_hand_cap: bool,
    pub forfeited_seat: Option<SeatId>,
    pub final_stacks: [u64; 2],
    pub stats: [HudStats; 2],
}

/// Paired mirror-match outcome using identical pre-shuffled decks with swapped seats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicatePairOutcome {
    pub deal_seed: u64,
    /// Match A: candidate at seat 0 (BTN hand 1), opponent at seat 1.
    pub match_a: HuMatchOutcome,
    /// Match B: opponent at seat 0 (BTN hand 1), candidate at seat 1.
    pub match_b: HuMatchOutcome,
    pub candidate_wins: u8,
    pub opponent_wins: u8,
    pub draws: u8,
}

/// Configuration for duplicate Heads-Up freezeout simulations.
#[derive(Debug, Clone)]
pub struct DuplicateMatchConfig {
    pub starting_stack: u64,
    pub blind_schedule: BlindSchedule,
    pub max_hands: u64,
    pub measure_latency: bool,
    pub timeout_policy: DecisionTimeoutPolicy,
}

impl Default for DuplicateMatchConfig {
    fn default() -> Self {
        Self {
            starting_stack: 10_000,
            blind_schedule: BlindSchedule::heads_up_100bb_20h(),
            max_hands: 1_000,
            measure_latency: false,
            timeout_policy: DecisionTimeoutPolicy::default(),
        }
    }
}

/// Aggregated statistics for one bot matchup over multiple duplicate HU pairs.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicateMatchupSummary {
    pub candidate_name: String,
    pub opponent_name: String,
    pub pairs_completed: usize,
    pub matches_played: usize,
    pub total_hands: u64,
    pub candidate_wins: usize,
    pub opponent_wins: usize,
    pub draws: usize,
    pub candidate_sweeps: usize,
    pub splits: usize,
    pub opponent_sweeps: usize,
    /// Average hands played across matches won by the candidate (tiebreaker metric).
    pub avg_hands_to_win_candidate: f64,
    /// Average hands played across matches won by the opponent.
    pub avg_hands_to_win_opponent: f64,
    /// Candidate match win rate in `[0.0, 1.0]` (draws count as 0.5).
    pub win_rate: f64,
    /// Half-width of the 95% confidence interval over paired scores.
    pub win_rate_ci95: f64,
    /// Candidate bb/100 across played hands (relative to initial big blind).
    pub bb_per_100: f64,
    /// Half-width of the 95% confidence interval for paired `bb/100`.
    pub bb_per_100_ci95: f64,
    pub candidate_stats: HudStats,
    pub opponent_stats: HudStats,
    pub candidate_latency: LatencySummary,
    pub opponent_latency: LatencySummary,
}

/// Result of a full duplicate Heads-Up series (or fixed-stack hand series).
#[derive(Debug, Clone)]
pub struct SeriesResult {
    pub matchups: Vec<DuplicateMatchupSummary>,
    pub cancelled: bool,
    pub elapsed: Duration,
}

fn derive_seed(base: u64, salt: u64) -> u64 {
    // SplitMix64 mixing so deck RNG and per-seat bot RNGs are strictly independent.
    let mut z = base.wrapping_add(salt.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn mean_and_ci95(values: &[f64]) -> (f64, f64) {
    let n = values.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let mean = values.iter().sum::<f64>() / n as f64;
    if n < 2 {
        return (mean, 0.0);
    }
    let var = values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / (n - 1) as f64;
    let se = (var / n as f64).sqrt();
    (mean, 1.96 * se)
}

/// Pre-generates `count` deterministically shuffled decks for `variant` from `deal_seed`.
pub fn generate_decks<V: Variant>(variant: &V, deal_seed: u64, count: usize) -> Vec<Deck> {
    let mut deck_rng = StdRng::seed_from_u64(derive_seed(deal_seed, 0xD00D));
    (0..count)
        .map(|_| {
            let mut deck = variant.build_deck();
            deck.shuffle(&mut deck_rng);
            deck
        })
        .collect()
}

/// Runs a single seeded Sit-and-Go tournament to completion, invoking `on_event` for every [`GameEvent`].
///
/// Deck shuffling and each seat's bot RNG are strictly separated so differing bot RNG
/// consumption never perturbs the card sequence.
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

    let mut deck_rng = StdRng::seed_from_u64(derive_seed(seed, 0));
    let mut bot_rngs: Vec<StdRng> = (0..bots.len())
        .map(|i| StdRng::seed_from_u64(derive_seed(seed, (i + 1) as u64)))
        .collect();
    for bot in bots.iter_mut() {
        bot.on_new_match();
    }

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
                let events = table.start_hand(&mut deck_rng)?;
                for ev in &events {
                    on_event(ev);
                }
            }
            TablePhase::AwaitingAction(seat) => {
                let view = table.player_view(seat);
                let action = bots[seat].decide(&view, &mut bot_rngs[seat]);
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
///
/// `cancel` is checked before each tournament. The returned flag is `true` if the batch stopped
/// early, in which case the summary covers only the tournaments that completed.
pub fn run_batch<V, C, B>(
    base_seed: u64,
    count: usize,
    mut make_config: C,
    mut make_bots: B,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(SimProgress),
) -> Result<(SimulationSummary, bool), EngineError>
where
    V: Variant,
    C: FnMut(usize) -> TableConfig<V>,
    B: FnMut(usize) -> Vec<Box<dyn Bot>>,
{
    let mut wins_by_seat: Vec<usize> = Vec::new();
    let mut finish_sum_by_seat: Vec<usize> = Vec::new();
    let mut total_hands = 0u64;
    let mut completed = 0usize;
    let mut cancelled = false;

    for i in 0..count {
        let config = make_config(i);
        let seat_count = config.player_names.len();
        if wins_by_seat.is_empty() {
            wins_by_seat.resize(seat_count, 0);
            finish_sum_by_seat.resize(seat_count, 0);
        }
        // Checked after sizing the per-seat vectors so they are valid even if nothing ran.
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }

        let mut bots = make_bots(i);
        let result = run_tournament(config, &mut bots, base_seed + i as u64, Some(10_000), |_| {})?;
        total_hands += result.hands_played;
        wins_by_seat[result.winner] += 1;
        for standing in &result.standings {
            finish_sum_by_seat[standing.seat] += standing.finish_place;
        }
        completed += 1;
        on_progress(SimProgress {
            completed,
            total: count,
            hands_played: total_hands,
        });
    }

    let average_finish_by_seat = finish_sum_by_seat
        .into_iter()
        .map(|sum| sum as f64 / completed.max(1) as f64)
        .collect();

    Ok((
        SimulationSummary {
            tournaments_run: completed,
            total_hands,
            wins_by_seat,
            average_finish_by_seat,
        },
        cancelled,
    ))
}

/// Action played on behalf of a bot that overran its time budget: check if free, else fold.
fn timeout_fallback(view: &PlayerView) -> PlayerAction {
    if view.legal_actions.is_some_and(|l| l.can_check) {
        PlayerAction::Check
    } else {
        PlayerAction::Fold
    }
}

fn play_single_hu_freezeout(
    config: &DuplicateMatchConfig,
    bot_0: &mut dyn Bot,
    bot_1: &mut dyn Bot,
    decks: &[Deck],
    match_seed: u64,
    lat_0: &mut Option<Vec<u64>>,
    lat_1: &mut Option<Vec<u64>>,
) -> Result<HuMatchOutcome, EngineError> {
    let table_cfg = TableConfig {
        variant: TexasHoldem::no_limit(),
        player_names: vec![bot_0.name().to_string(), bot_1.name().to_string()],
        starting_stack: config.starting_stack,
        blind_schedule: config.blind_schedule.clone(),
    };
    let mut table = Table::new(table_cfg)?;
    let mut tracker = HandStatsTracker::new(2);
    let mut fallback_deck_rng = StdRng::seed_from_u64(derive_seed(match_seed, 0xF00D));
    let mut bot_rngs = [
        StdRng::seed_from_u64(derive_seed(match_seed, 1)),
        StdRng::seed_from_u64(derive_seed(match_seed, 2)),
    ];
    bot_0.on_new_match();
    bot_1.on_new_match();

    let mut consecutive_timeouts = [0u32; 2];
    let mut total_timeouts = [0u64; 2];
    let mut max_consecutive = [0u32; 2];
    let limit = config.timeout_policy.limit;
    let max_consec_limit = config.timeout_policy.max_consecutive_timeouts;
    let measure = config.measure_latency || limit.is_some();

    let finalize = |table: &Table<TexasHoldem>,
                    tracker: HandStatsTracker,
                    winner: Option<SeatId>,
                    hit_hand_cap: bool,
                    forfeited_seat: Option<SeatId>,
                    total_timeouts: [u64; 2],
                    max_consecutive: [u32; 2]| {
        let mut stats_vec = tracker.into_stats();
        let mut s1 = stats_vec.pop().unwrap_or_default();
        let mut s0 = stats_vec.pop().unwrap_or_default();
        s0.timeouts = total_timeouts[0];
        s0.max_consecutive_timeouts = max_consecutive[0];
        s1.timeouts = total_timeouts[1];
        s1.max_consecutive_timeouts = max_consecutive[1];
        HuMatchOutcome {
            winner,
            hands_played: table.hand_number(),
            hit_hand_cap,
            forfeited_seat,
            final_stacks: [table.seats()[0].stack, table.seats()[1].stack],
            stats: [s0, s1],
        }
    };

    loop {
        match table.phase() {
            TablePhase::Finished { winner } => {
                return Ok(finalize(
                    &table,
                    tracker,
                    Some(winner),
                    false,
                    None,
                    total_timeouts,
                    max_consecutive,
                ));
            }
            TablePhase::BetweenHands => {
                let hand_idx = table.hand_number() as usize;
                if table.hand_number() >= config.max_hands {
                    let s0 = table.seats()[0].stack;
                    let s1 = table.seats()[1].stack;
                    let winner = match s0.cmp(&s1) {
                        std::cmp::Ordering::Greater => Some(0),
                        std::cmp::Ordering::Less => Some(1),
                        std::cmp::Ordering::Equal => None,
                    };
                    return Ok(finalize(
                        &table,
                        tracker,
                        winner,
                        true,
                        None,
                        total_timeouts,
                        max_consecutive,
                    ));
                }
                let deck = if let Some(d) = decks.get(hand_idx) {
                    d.clone()
                } else {
                    let mut d = table.variant().build_deck();
                    d.shuffle(&mut fallback_deck_rng);
                    d
                };
                let events = table.start_hand_with_deck(deck)?;
                for ev in &events {
                    tracker.record_event(ev);
                }
            }
            TablePhase::AwaitingAction(seat) => {
                let view = table.player_view(seat);
                let t0 = if measure { Some(Instant::now()) } else { None };
                let mut action = if seat == 0 {
                    bot_0.decide_with_budget(&view, &mut bot_rngs[0], limit)
                } else {
                    bot_1.decide_with_budget(&view, &mut bot_rngs[1], limit)
                };
                if let Some(start) = t0 {
                    let elapsed = start.elapsed();
                    let us = elapsed.as_micros().min(u64::MAX as u128) as u64;
                    if seat == 0 {
                        if let Some(buf) = lat_0.as_mut() {
                            buf.push(us);
                        }
                    } else if let Some(buf) = lat_1.as_mut() {
                        buf.push(us);
                    }
                    if let Some(budget) = limit {
                        if elapsed > budget {
                            total_timeouts[seat] += 1;
                            consecutive_timeouts[seat] += 1;
                            max_consecutive[seat] =
                                max_consecutive[seat].max(consecutive_timeouts[seat]);
                            if max_consec_limit > 0
                                && consecutive_timeouts[seat] >= max_consec_limit
                            {
                                return Ok(finalize(
                                    &table,
                                    tracker,
                                    Some(1 - seat),
                                    false,
                                    Some(seat),
                                    total_timeouts,
                                    max_consecutive,
                                ));
                            }
                            action = timeout_fallback(&view);
                        } else {
                            consecutive_timeouts[seat] = 0;
                        }
                    }
                }
                let events = table.apply_action(seat, action)?;
                for ev in &events {
                    tracker.record_event(ev);
                }
            }
        }
    }
}

/// Runs a single duplicate Heads-Up freezeout pair (seat-swapped with identical decks).
///
/// Match A seats `candidate` at seat 0 (button on hand 1); Match B swaps seats with the exact
/// same deck sequence so card-distribution variance largely cancels out.
pub fn run_duplicate_pair(
    config: &DuplicateMatchConfig,
    candidate: &mut dyn Bot,
    opponent: &mut dyn Bot,
    deal_seed: u64,
    cand_latencies: &mut Option<Vec<u64>>,
    opp_latencies: &mut Option<Vec<u64>>,
) -> Result<DuplicatePairOutcome, EngineError> {
    let variant = TexasHoldem::no_limit();
    // Pre-generate enough decks up front for typical matches; fallback RNG extends past this if needed.
    let pregen = (config.max_hands as usize).min(200);
    let decks = generate_decks(&variant, deal_seed, pregen);

    let match_a = play_single_hu_freezeout(
        config,
        candidate,
        opponent,
        &decks,
        derive_seed(deal_seed, 0xA0),
        cand_latencies,
        opp_latencies,
    )?;
    let match_b = play_single_hu_freezeout(
        config,
        opponent,
        candidate,
        &decks,
        derive_seed(deal_seed, 0xB0),
        opp_latencies,
        cand_latencies,
    )?;

    let mut candidate_wins = 0u8;
    let mut opponent_wins = 0u8;
    let mut draws = 0u8;
    match match_a.winner {
        Some(0) => candidate_wins += 1,
        Some(1) => opponent_wins += 1,
        _ => draws += 1,
    }
    match match_b.winner {
        Some(1) => candidate_wins += 1,
        Some(0) => opponent_wins += 1,
        _ => draws += 1,
    }

    Ok(DuplicatePairOutcome {
        deal_seed,
        match_a,
        match_b,
        candidate_wins,
        opponent_wins,
        draws,
    })
}

/// Runs `pairs` duplicate Heads-Up freezeout pairs between `candidate` and `opponent`.
#[allow(clippy::too_many_arguments)]
pub fn run_duplicate_match(
    config: &DuplicateMatchConfig,
    pairs: usize,
    base_seed: u64,
    make_candidate: &mut dyn FnMut() -> Box<dyn Bot>,
    make_opponent: &mut dyn FnMut() -> Box<dyn Bot>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(SimProgress),
) -> Result<(DuplicateMatchupSummary, bool), EngineError> {
    let mut cand = make_candidate();
    let mut opp = make_opponent();
    let cand_name = cand.name().to_string();
    let opp_name = opp.name().to_string();

    let mut cand_lat = if config.measure_latency || config.timeout_policy.limit.is_some() {
        Some(Vec::new())
    } else {
        None
    };
    let mut opp_lat = if config.measure_latency || config.timeout_policy.limit.is_some() {
        Some(Vec::new())
    } else {
        None
    };

    let bb = config.blind_schedule.forced_bets_for_hand(1).big_blind.max(1) as f64;
    let mut total_hands = 0u64;
    let mut cand_wins = 0usize;
    let mut opp_wins = 0usize;
    let mut draws = 0usize;
    let mut cand_sweeps = 0usize;
    let mut splits = 0usize;
    let mut opp_sweeps = 0usize;
    let mut cand_win_hands_sum = 0u64;
    let mut opp_win_hands_sum = 0u64;
    let mut cand_stats = HudStats::default();
    let mut opp_stats = HudStats::default();
    let mut pair_scores: Vec<f64> = Vec::with_capacity(pairs);
    let mut pair_bb100: Vec<f64> = Vec::with_capacity(pairs);
    let mut cancelled = false;

    for i in 0..pairs {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let deal_seed = base_seed.wrapping_add(i as u64);
        let outcome = run_duplicate_pair(
            config,
            cand.as_mut(),
            opp.as_mut(),
            deal_seed,
            &mut cand_lat,
            &mut opp_lat,
        )?;

        let pair_hands = outcome.match_a.hands_played + outcome.match_b.hands_played;
        total_hands += pair_hands;
        cand_wins += outcome.candidate_wins as usize;
        opp_wins += outcome.opponent_wins as usize;
        draws += outcome.draws as usize;

        if outcome.candidate_wins == 2 {
            cand_sweeps += 1;
        } else if outcome.opponent_wins == 2 {
            opp_sweeps += 1;
        } else {
            splits += 1;
        }

        if outcome.match_a.winner == Some(0) {
            cand_win_hands_sum += outcome.match_a.hands_played;
        } else if outcome.match_a.winner == Some(1) {
            opp_win_hands_sum += outcome.match_a.hands_played;
        }
        if outcome.match_b.winner == Some(1) {
            cand_win_hands_sum += outcome.match_b.hands_played;
        } else if outcome.match_b.winner == Some(0) {
            opp_win_hands_sum += outcome.match_b.hands_played;
        }

        cand_stats.merge(&outcome.match_a.stats[0]);
        opp_stats.merge(&outcome.match_a.stats[1]);
        opp_stats.merge(&outcome.match_b.stats[0]);
        cand_stats.merge(&outcome.match_b.stats[1]);

        let score = (outcome.candidate_wins as f64 + 0.5 * outcome.draws as f64) / 2.0;
        pair_scores.push(score);

        let start = config.starting_stack as f64;
        let cand_net = (outcome.match_a.final_stacks[0] as f64 - start)
            + (outcome.match_b.final_stacks[1] as f64 - start);
        if pair_hands > 0 {
            pair_bb100.push((cand_net / bb) * (100.0 / pair_hands as f64));
        }

        on_progress(SimProgress {
            completed: i + 1,
            total: pairs,
            hands_played: total_hands,
        });
    }

    let pairs_completed = pair_scores.len();
    let matches_played = pairs_completed * 2;
    let (win_rate, win_rate_ci95) = mean_and_ci95(&pair_scores);
    let (bb_per_100, bb_per_100_ci95) = mean_and_ci95(&pair_bb100);
    let avg_hands_to_win_candidate = if cand_wins == 0 {
        0.0
    } else {
        cand_win_hands_sum as f64 / cand_wins as f64
    };
    let avg_hands_to_win_opponent = if opp_wins == 0 {
        0.0
    } else {
        opp_win_hands_sum as f64 / opp_wins as f64
    };

    Ok((
        DuplicateMatchupSummary {
            candidate_name: cand_name,
            opponent_name: opp_name,
            pairs_completed,
            matches_played,
            total_hands,
            candidate_wins: cand_wins,
            opponent_wins: opp_wins,
            draws,
            candidate_sweeps: cand_sweeps,
            splits,
            opponent_sweeps: opp_sweeps,
            avg_hands_to_win_candidate,
            avg_hands_to_win_opponent,
            win_rate,
            win_rate_ci95,
            bb_per_100,
            bb_per_100_ci95,
            candidate_stats: cand_stats,
            opponent_stats: opp_stats,
            candidate_latency: LatencySummary::from_samples(cand_lat.unwrap_or_default()),
            opponent_latency: LatencySummary::from_samples(opp_lat.unwrap_or_default()),
        },
        cancelled,
    ))
}

/// Runs `pairs` duplicate fixed-stack Heads-Up hands (resetting stacks every hand with
/// swapped seats on the exact same deck) for ultra-low-variance `bb/100` comparison.
///
/// Decisions over the time limit are counted and replaced with check/fold, but never forfeit:
/// every hand stands alone, so `max_consecutive_timeouts` in the policy is ignored and the
/// reported consecutive-timeout streak is measured within a single hand.
#[allow(clippy::too_many_arguments)]
pub fn run_duplicate_hands(
    config: &DuplicateMatchConfig,
    pairs: usize,
    base_seed: u64,
    make_candidate: &mut dyn FnMut() -> Box<dyn Bot>,
    make_opponent: &mut dyn FnMut() -> Box<dyn Bot>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(SimProgress),
) -> Result<(DuplicateMatchupSummary, bool), EngineError> {
    let mut cand = make_candidate();
    let mut opp = make_opponent();
    let cand_name = cand.name().to_string();
    let opp_name = opp.name().to_string();
    let variant = TexasHoldem::no_limit();
    let blinds = config.blind_schedule.forced_bets_for_hand(1);
    let bb = blinds.big_blind.max(1) as f64;
    let measure = config.measure_latency || config.timeout_policy.limit.is_some();
    let limit = config.timeout_policy.limit;

    let mut cand_lat: Vec<u64> = Vec::new();
    let mut opp_lat: Vec<u64> = Vec::new();
    let mut cand_stats = HudStats::default();
    let mut opp_stats = HudStats::default();
    let mut pair_bb100: Vec<f64> = Vec::with_capacity(pairs);
    let mut pair_scores: Vec<f64> = Vec::with_capacity(pairs);
    let mut cand_wins = 0usize;
    let mut opp_wins = 0usize;
    let mut draws = 0usize;
    let mut cancelled = false;

    for i in 0..pairs {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let deal_seed = base_seed.wrapping_add(i as u64);
        let deck = generate_decks(&variant, deal_seed, 1).pop().expect("1 deck");

        let play_hand = |bot_0: &mut dyn Bot,
                         bot_1: &mut dyn Bot,
                         d: Deck,
                         seed: u64,
                         lat_0: &mut Vec<u64>,
                         lat_1: &mut Vec<u64>|
         -> Result<([u64; 2], HudStats, HudStats), EngineError> {
            let mut table = Table::new(TableConfig {
                variant: TexasHoldem::no_limit(),
                player_names: vec![bot_0.name().to_string(), bot_1.name().to_string()],
                starting_stack: config.starting_stack,
                blind_schedule: BlindSchedule::fixed(blinds),
            })?;
            bot_0.on_new_match();
            bot_1.on_new_match();
            let mut tracker = HandStatsTracker::new(2);
            let mut rngs = [
                StdRng::seed_from_u64(derive_seed(seed, 1)),
                StdRng::seed_from_u64(derive_seed(seed, 2)),
            ];
            let mut timeouts = [0u64; 2];
            let mut consecutive = [0u32; 2];
            let mut max_consecutive = [0u32; 2];
            let start_evs = table.start_hand_with_deck(d)?;
            for ev in &start_evs {
                tracker.record_event(ev);
            }
            while let TablePhase::AwaitingAction(seat) = table.phase() {
                let view = table.player_view(seat);
                let t0 = if measure { Some(Instant::now()) } else { None };
                let mut action = if seat == 0 {
                    bot_0.decide_with_budget(&view, &mut rngs[0], limit)
                } else {
                    bot_1.decide_with_budget(&view, &mut rngs[1], limit)
                };
                if let Some(st) = t0 {
                    let elapsed = st.elapsed();
                    let us = elapsed.as_micros().min(u64::MAX as u128) as u64;
                    if seat == 0 {
                        lat_0.push(us);
                    } else {
                        lat_1.push(us);
                    }
                    if limit.is_some_and(|budget| elapsed > budget) {
                        timeouts[seat] += 1;
                        consecutive[seat] += 1;
                        max_consecutive[seat] = max_consecutive[seat].max(consecutive[seat]);
                        action = timeout_fallback(&view);
                    } else {
                        consecutive[seat] = 0;
                    }
                }
                let evs = table.apply_action(seat, action)?;
                for ev in &evs {
                    tracker.record_event(ev);
                }
            }
            let mut s = tracker.into_stats();
            let mut s1 = s.pop().unwrap_or_default();
            let mut s0 = s.pop().unwrap_or_default();
            s0.timeouts = timeouts[0];
            s0.max_consecutive_timeouts = max_consecutive[0];
            s1.timeouts = timeouts[1];
            s1.max_consecutive_timeouts = max_consecutive[1];
            Ok(([table.seats()[0].stack, table.seats()[1].stack], s0, s1))
        };

        let (stacks_a, sa0, sa1) = play_hand(
            cand.as_mut(),
            opp.as_mut(),
            deck.clone(),
            derive_seed(deal_seed, 0xA1),
            &mut cand_lat,
            &mut opp_lat,
        )?;
        let (stacks_b, sb0, sb1) = play_hand(
            opp.as_mut(),
            cand.as_mut(),
            deck,
            derive_seed(deal_seed, 0xB1),
            &mut opp_lat,
            &mut cand_lat,
        )?;

        cand_stats.merge(&sa0);
        opp_stats.merge(&sa1);
        opp_stats.merge(&sb0);
        cand_stats.merge(&sb1);

        let start = config.starting_stack as f64;
        let net = (stacks_a[0] as f64 - start) + (stacks_b[1] as f64 - start);
        pair_bb100.push((net / bb) * 50.0); // 100 / 2 hands = 50
        match net.partial_cmp(&0.0) {
            Some(std::cmp::Ordering::Greater) => {
                cand_wins += 1;
                pair_scores.push(1.0);
            }
            Some(std::cmp::Ordering::Less) => {
                opp_wins += 1;
                pair_scores.push(0.0);
            }
            _ => {
                draws += 1;
                pair_scores.push(0.5);
            }
        }

        on_progress(SimProgress {
            completed: i + 1,
            total: pairs,
            hands_played: ((i + 1) * 2) as u64,
        });
    }

    let pairs_completed = pair_scores.len();
    let (win_rate, win_rate_ci95) = mean_and_ci95(&pair_scores);
    let (bb_per_100, bb_per_100_ci95) = mean_and_ci95(&pair_bb100);

    Ok((
        DuplicateMatchupSummary {
            candidate_name: cand_name,
            opponent_name: opp_name,
            pairs_completed,
            matches_played: pairs_completed * 2,
            total_hands: (pairs_completed * 2) as u64,
            candidate_wins: cand_wins,
            opponent_wins: opp_wins,
            draws,
            candidate_sweeps: cand_wins,
            splits: draws,
            opponent_sweeps: opp_wins,
            avg_hands_to_win_candidate: 1.0,
            avg_hands_to_win_opponent: 1.0,
            win_rate,
            win_rate_ci95,
            bb_per_100,
            bb_per_100_ci95,
            candidate_stats: cand_stats,
            opponent_stats: opp_stats,
            candidate_latency: LatencySummary::from_samples(cand_lat),
            opponent_latency: LatencySummary::from_samples(opp_lat),
        },
        cancelled,
    ))
}

/// Runs a candidate bot against a slice of opponent factories in duplicate HU freezeout pairs.
#[allow(clippy::too_many_arguments)]
pub fn run_duplicate_gauntlet(
    config: &DuplicateMatchConfig,
    pairs_per_opponent: usize,
    base_seed: u64,
    make_candidate: &mut dyn FnMut() -> Box<dyn Bot>,
    opponents: &mut [Box<dyn FnMut() -> Box<dyn Bot>>],
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(SimProgress),
) -> Result<SeriesResult, EngineError> {
    let start = Instant::now();
    let total_pairs = pairs_per_opponent * opponents.len();
    let mut completed_so_far = 0usize;
    let mut hands_so_far = 0u64;
    let mut matchups = Vec::with_capacity(opponents.len());
    let mut cancelled = false;

    for (idx, make_opp) in opponents.iter_mut().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let seed = derive_seed(base_seed, (idx + 1) as u64);
        let (summary, was_cancelled) = run_duplicate_match(
            config,
            pairs_per_opponent,
            seed,
            make_candidate,
            make_opp.as_mut(),
            cancel,
            |p| {
                on_progress(SimProgress {
                    completed: completed_so_far + p.completed,
                    total: total_pairs,
                    hands_played: hands_so_far + p.hands_played,
                });
            },
        )?;
        completed_so_far += summary.pairs_completed;
        hands_so_far += summary.total_hands;
        matchups.push(summary);
        if was_cancelled {
            cancelled = true;
            break;
        }
    }

    Ok(SeriesResult {
        matchups,
        cancelled,
        elapsed: start.elapsed(),
    })
}

/// Runs an all-vs-all duplicate HU freezeout round-robin matrix across `factories`.
pub fn run_round_robin(
    config: &DuplicateMatchConfig,
    pairs_per_matchup: usize,
    base_seed: u64,
    factories: &mut [Box<dyn FnMut() -> Box<dyn Bot>>],
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(SimProgress),
) -> Result<SeriesResult, EngineError> {
    let start = Instant::now();
    let n = factories.len();
    let matchup_count = n.saturating_mul(n.saturating_sub(1)) / 2;
    let total_pairs = matchup_count * pairs_per_matchup;
    let mut completed_so_far = 0usize;
    let mut hands_so_far = 0u64;
    let mut matchups = Vec::with_capacity(matchup_count);
    let mut cancelled = false;
    let mut pair_idx = 0u64;

    for i in 0..n {
        let (left, right) = factories.split_at_mut(i + 1);
        let make_a = &mut left[i];
        for make_b in right.iter_mut() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            pair_idx += 1;
            let seed = derive_seed(base_seed, pair_idx);
            let (summary, was_cancelled) = run_duplicate_match(
                config,
                pairs_per_matchup,
                seed,
                make_a.as_mut(),
                make_b.as_mut(),
                cancel,
                |p| {
                    on_progress(SimProgress {
                        completed: completed_so_far + p.completed,
                        total: total_pairs,
                        hands_played: hands_so_far + p.hands_played,
                    });
                },
            )?;
            completed_so_far += summary.pairs_completed;
            hands_so_far += summary.total_hands;
            matchups.push(summary);
            if was_cancelled {
                cancelled = true;
                break;
            }
        }
        if cancelled {
            break;
        }
    }

    Ok(SeriesResult {
        matchups,
        cancelled,
        elapsed: start.elapsed(),
    })
}

#[cfg(test)]
mod tests {
    use rand::{Rng, RngCore};

    use super::*;
    use crate::rules::{BlindLevel, ForcedBets, TexasHoldem};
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

    /// Always wants to call or check, but overruns any small time budget.
    struct TestSlowBot(Duration);
    impl Bot for TestSlowBot {
        fn name(&self) -> &str {
            "Slow"
        }
        fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
            std::thread::sleep(self.0);
            TestCallBot("Slow").decide(view, rng)
        }
    }

    struct TestRngHungryBot(&'static str, usize);
    impl Bot for TestRngHungryBot {
        fn name(&self) -> &str {
            self.0
        }
        fn decide(&mut self, view: &PlayerView, rng: &mut dyn RngCore) -> PlayerAction {
            for _ in 0..self.1 {
                let _ = rng.next_u64();
            }
            TestCallBot(self.0).decide(view, rng)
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
    fn bot_rng_consumption_does_not_shift_deck_shuffles() {
        let cfg = TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["A".into(), "B".into()],
            starting_stack: 500,
            blind_schedule: BlindSchedule::fixed(ForcedBets::blinds(10, 20)),
        };

        let mut boards_a = Vec::new();
        let mut bots_a: Vec<Box<dyn Bot>> = vec![
            Box::new(TestRngHungryBot("A", 0)),
            Box::new(TestRngHungryBot("B", 0)),
        ];
        run_tournament(cfg.clone(), &mut bots_a, 99, Some(500), |e| {
            if let GameEvent::StreetDealt { cards, .. } = e {
                boards_a.push(cards.clone());
            }
        })
        .expect("run a");

        let mut boards_b = Vec::new();
        let mut bots_b: Vec<Box<dyn Bot>> = vec![
            Box::new(TestRngHungryBot("A", 160)),
            Box::new(TestRngHungryBot("B", 37)),
        ];
        run_tournament(cfg, &mut bots_b, 99, Some(500), |e| {
            if let GameEvent::StreetDealt { cards, .. } = e {
                boards_b.push(cards.clone());
            }
        })
        .expect("run b");

        assert_eq!(boards_a, boards_b);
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
        let (summary, cancelled) = run_batch(
            1000,
            50,
            |_| six_max_config(),
            |_| six_max_bots(),
            &AtomicBool::new(false),
            |_| {},
        )
        .expect("batch run");

        assert!(!cancelled);
        assert_eq!(summary.tournaments_run, 50);
        assert!(summary.total_hands >= 50);
        assert_eq!(summary.wins_by_seat.iter().sum::<usize>(), 50);
        let mean_avg_finish: f64 = summary.average_finish_by_seat.iter().sum::<f64>() / 6.0;
        assert!((mean_avg_finish - 3.5).abs() < 1e-9);
    }

    #[test]
    fn cancelled_batch_reports_only_completed_tournaments() {
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let (summary, cancelled) = run_batch(
            1000,
            50,
            |_| six_max_config(),
            |_| six_max_bots(),
            &cancel,
            |p| {
                seen.push((p.completed, p.total));
                if p.completed == 3 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        )
        .expect("batch run");

        assert!(cancelled);
        assert_eq!(seen, vec![(1, 50), (2, 50), (3, 50)]);
        assert_eq!(summary.tournaments_run, 3);
        assert_eq!(summary.wins_by_seat.iter().sum::<usize>(), 3);
        let mean_avg_finish: f64 = summary.average_finish_by_seat.iter().sum::<f64>() / 6.0;
        assert!((mean_avg_finish - 3.5).abs() < 1e-9);
    }

    #[test]
    fn duplicate_match_and_hands_respect_seat_swaps_and_hand_cap() {
        let cancel = AtomicBool::new(false);
        let cfg = DuplicateMatchConfig {
            starting_stack: 1_000,
            blind_schedule: BlindSchedule::heads_up_100bb_20h(),
            max_hands: 1_000,
            measure_latency: true,
            timeout_policy: DecisionTimeoutPolicy::default(),
        };

        let (summary, cancelled) = run_duplicate_match(
            &cfg,
            4,
            123,
            &mut || Box::new(TestCallBot("CallA")),
            &mut || Box::new(TestRandomBot("RandB")),
            &cancel,
            |_| {},
        )
        .expect("dup match");
        assert!(!cancelled);
        assert_eq!(summary.pairs_completed, 4);
        assert_eq!(summary.matches_played, 8);
        assert_eq!(summary.candidate_wins + summary.opponent_wins + summary.draws, 8);
        assert!(summary.candidate_latency.samples > 0);

        let (hands_summary, hands_cancelled) = run_duplicate_hands(
            &cfg,
            10,
            456,
            &mut || Box::new(TestCallBot("CallA")),
            &mut || Box::new(TestCallBot("CallB")),
            &cancel,
            |_| {},
        )
        .expect("dup hands");
        assert!(!hands_cancelled);
        // Identical symmetric bots on swapped identical decks must cancel to exactly 0 bb/100!
        assert!(hands_summary.bb_per_100.abs() < 1e-9);
        assert_eq!(hands_summary.draws, 10);
    }

    #[test]
    fn duplicate_hands_count_timeouts_and_check_or_fold_without_forfeit() {
        let cfg = DuplicateMatchConfig {
            timeout_policy: DecisionTimeoutPolicy {
                limit: Some(Duration::from_millis(5)),
                max_consecutive_timeouts: 1,
            },
            ..DuplicateMatchConfig::default()
        };
        let (summary, cancelled) = run_duplicate_hands(
            &cfg,
            5,
            789,
            &mut || Box::new(TestSlowBot(Duration::from_millis(10))),
            &mut || Box::new(TestCallBot("Fast")),
            &AtomicBool::new(false),
            |_| {},
        )
        .expect("dup hands");

        // A forfeit limit of 1 must not stop the run.
        assert!(!cancelled);
        assert_eq!(summary.pairs_completed, 5);
        // Every slow decision is late, so its intended calls never reach the table.
        assert!(summary.candidate_stats.timeouts > 0);
        assert_eq!(
            summary.candidate_stats.timeouts,
            summary.candidate_latency.samples as u64
        );
        assert_eq!(summary.candidate_stats.calls, 0);
        assert_eq!(summary.candidate_stats.vpip_hands, 0);
    }
}
