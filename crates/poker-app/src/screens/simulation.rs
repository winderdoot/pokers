use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use poker_bots::BotKind;
use poker_engine::{
    BlindLevel, BlindSchedule, Bot, DecisionTimeoutPolicy, DuplicateMatchConfig,
    DuplicateMatchupSummary, ForcedBets, HudStats, LatencySummary, SimProgress, TableConfig,
    TexasHoldem, run_batch, run_duplicate_gauntlet, run_duplicate_hands, run_duplicate_match,
    run_round_robin,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::{AppWindow, ExternalBotFactory, SimBotItem, SimMatrixRow, SimPairwiseCell, SimResultRow};

const POLL_INTERVAL_MS: u64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimMode {
    Duplicate1v1 = 0,
    Gauntlet = 1,
    RoundRobin = 2,
    FixedStackHands = 3,
    SitAndGo = 4,
}

impl SimMode {
    pub fn from_int(v: i32) -> Self {
        match v {
            0 => Self::Duplicate1v1,
            2 => Self::RoundRobin,
            3 => Self::FixedStackHands,
            4 => Self::SitAndGo,
            _ => Self::Gauntlet,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Duplicate1v1 => "Duplicate Match (1v1)",
            Self::Gauntlet => "Baseline Gauntlet (1vN)",
            Self::RoundRobin => "Round Robin Matrix",
            Self::FixedStackHands => "Fixed-Stack Hands",
            Self::SitAndGo => "Custom Sit-and-Go (2–9)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimPreset {
    Hu100Bb20h = 0,
    Deep200Bb = 1,
    Short12Bb = 2,
    Custom = 3,
}

impl SimPreset {
    pub fn from_int(v: i32) -> Self {
        match v {
            1 => Self::Deep200Bb,
            2 => Self::Short12Bb,
            3 => Self::Custom,
            _ => Self::Hu100Bb20h,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockMode {
    Off = 0,
    Uploaded5s = 1,
    Remote30s = 2,
}

impl ClockMode {
    pub fn from_int(v: i32) -> Self {
        match v {
            0 => Self::Off,
            2 => Self::Remote30s,
            _ => Self::Uploaded5s,
        }
    }

    pub fn limit_duration(self) -> Option<Duration> {
        match self {
            Self::Off => None,
            Self::Uploaded5s => Some(Duration::from_millis(5_000)),
            Self::Remote30s => Some(Duration::from_millis(30_000)),
        }
    }

    pub fn warn_p99_ms(self) -> Option<f64> {
        match self {
            Self::Off => None,
            Self::Uploaded5s => Some(1_250.0), // 25% of 5s clock
            Self::Remote30s => Some(7_500.0),  // 25% of 30s clock
        }
    }
}

#[derive(Clone)]
enum BotSource {
    Builtin(BotKind),
    External(ExternalBotFactory),
}

impl BotSource {
    fn id(&self) -> &'static str {
        match self {
            Self::Builtin(k) => k.id(),
            Self::External(e) => e.id,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Builtin(k) => k.display_name(),
            Self::External(e) => e.name,
        }
    }

    fn description(&self) -> &'static str {
        match self {
            Self::Builtin(k) => k.description(),
            Self::External(e) => e.description,
        }
    }

    fn is_core_baseline(&self) -> bool {
        match self {
            Self::Builtin(k) => k.is_core_baseline(),
            Self::External(_) => false,
        }
    }

    fn is_external(&self) -> bool {
        matches!(self, Self::External(_))
    }

    fn factory(&self) -> Box<dyn FnMut() -> Box<dyn Bot>> {
        match self {
            Self::Builtin(k) => {
                let kind = *k;
                Box::new(move || kind.build())
            }
            Self::External(e) => {
                let build = e.build;
                Box::new(move || build())
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedSimParams {
    pub pairs: usize,
    pub starting_stack: u64,
    pub max_hands: u64,
    pub base_seed: u64,
    pub sb: u64,
    pub bb: u64,
    pub hands_per_level: u32,
}

#[derive(Debug, Clone)]
pub struct ResultRowData {
    pub rank: usize,
    pub label: String,
    pub sub_label: String,
    pub matches: usize,
    pub win_rate: f64,
    pub ci95: f64,
    pub sweep_rate: f64,
    pub avg_hands_to_win: f64,
    pub bb_per_100: f64,
    pub vpip: f64,
    pub pfr: f64,
    pub af: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub timeouts: u64,
    pub has_warning: bool,
}

#[derive(Debug, Clone)]
pub struct MatrixCellData {
    pub row_index: usize,
    pub col_index: usize,
    pub row_name: String,
    pub col_name: String,
    pub win_rate: String,
    pub avg_hands: String,
    pub record: String,
    pub win_pct_val: f32,
    pub is_self: bool,
}

#[derive(Debug, Clone)]
pub struct MatrixRowData {
    pub rank: usize,
    pub bot_name: String,
    pub cells: Vec<MatrixCellData>,
}

#[derive(Debug, Clone)]
pub struct CompletedReport {
    pub mode: SimMode,
    pub total_pairs: usize,
    pub total_hands: u64,
    pub elapsed: Duration,
    pub cancelled: bool,
    pub rows: Vec<ResultRowData>,
    pub matrix_headers: Vec<String>,
    pub matrix_rows: Vec<MatrixRowData>,
    pub warning_banner: String,
}

enum SimWorkerMsg {
    Progress(SimProgress),
    Finished(Result<CompletedReport, String>),
}

#[derive(Debug, Clone, Copy)]
pub struct SimFormInputs<'a> {
    pub pairs: &'a str,
    pub stack: &'a str,
    pub max_hands: &'a str,
    pub seed: &'a str,
    pub sb: &'a str,
    pub bb: &'a str,
    pub hands_per_level: &'a str,
}

/// Pure, UI-independent state for the Simulation Lab screen.
pub struct SimulationState {
    pub mode: SimMode,
    pub preset: SimPreset,
    pub clock_mode: ClockMode,
    pub measure_latency: bool,
    bots: Vec<BotSource>,
    pub candidate_idx: usize,
    pub opponent_selected: Vec<bool>,
    pub last_report: Option<CompletedReport>,
}

impl SimulationState {
    pub fn new(extra_bots: Vec<ExternalBotFactory>) -> Self {
        let mut bots: Vec<BotSource> = extra_bots.into_iter().map(BotSource::External).collect();
        bots.extend(BotKind::ALL.into_iter().map(BotSource::Builtin));

        // Default candidate: first external bot if present, otherwise EquitySharkBot.
        let candidate_idx = bots
            .iter()
            .position(|b| b.is_external())
            .or_else(|| bots.iter().position(|b| b.id() == BotKind::EquityShark.id()))
            .unwrap_or(0);

        let opponent_selected: Vec<bool> = bots.iter().map(BotSource::is_core_baseline).collect();

        Self {
            mode: SimMode::Gauntlet,
            preset: SimPreset::Hu100Bb20h,
            clock_mode: ClockMode::Uploaded5s,
            measure_latency: true,
            bots,
            candidate_idx,
            opponent_selected,
            last_report: None,
        }
    }

    pub fn select_mode(&mut self, mode: SimMode) {
        self.mode = mode;
        if mode == SimMode::Duplicate1v1 {
            // Keep only the first selected opponent (different from candidate) for clarity.
            let chosen = self
                .opponent_selected
                .iter()
                .enumerate()
                .find(|&(i, &sel)| sel && i != self.candidate_idx)
                .map(|(i, _)| i)
                .or_else(|| (0..self.bots.len()).find(|&i| i != self.candidate_idx));
            self.opponent_selected.fill(false);
            if let Some(idx) = chosen {
                self.opponent_selected[idx] = true;
            }
        }
    }

    pub fn select_preset(&mut self, preset: SimPreset) {
        self.preset = preset;
    }

    pub fn preset_texts(preset: SimPreset) -> (&'static str, &'static str, &'static str, &'static str, &'static str) {
        // (stack, max_hands, sb, bb, hands_per_level)
        match preset {
            SimPreset::Hu100Bb20h => ("10000", "1000", "50", "100", "20"),
            SimPreset::Deep200Bb => ("20000", "1000", "50", "100", "20"),
            SimPreset::Short12Bb => ("1200", "500", "50", "100", "10"),
            SimPreset::Custom => ("10000", "1000", "50", "100", "20"),
        }
    }

    pub fn select_candidate(&mut self, idx: usize) {
        if idx < self.bots.len() {
            self.candidate_idx = idx;
            if self.mode == SimMode::Duplicate1v1 && self.opponent_selected[idx] {
                self.opponent_selected[idx] = false;
                if let Some(other) = (0..self.bots.len()).find(|&i| i != idx) {
                    self.opponent_selected[other] = true;
                }
            }
        }
    }

    pub fn toggle_opponent(&mut self, idx: usize) {
        if idx >= self.bots.len() {
            return;
        }
        if self.mode == SimMode::Duplicate1v1 {
            if idx == self.candidate_idx {
                return;
            }
            self.opponent_selected.fill(false);
            self.opponent_selected[idx] = true;
        } else {
            self.opponent_selected[idx] = !self.opponent_selected[idx];
        }
    }

    pub fn quick_select(&mut self, kind: i32) {
        match kind {
            0 => {
                // Core 5 baselines
                for (i, bot) in self.bots.iter().enumerate() {
                    self.opponent_selected[i] = bot.is_core_baseline();
                }
            }
            1 => {
                // All bots
                self.opponent_selected.fill(true);
            }
            _ => {
                self.opponent_selected.fill(false);
            }
        }
    }

    pub fn parse_and_validate(&self, input: SimFormInputs<'_>) -> Result<ParsedSimParams, String> {
        let pairs: usize = input
            .pairs
            .trim()
            .parse()
            .map_err(|_| "Pairs/count must be a positive integer.".to_string())?;
        if pairs == 0 {
            return Err("Pairs/count must be at least 1.".to_string());
        }
        let starting_stack: u64 = input
            .stack
            .trim()
            .parse()
            .map_err(|_| "Starting stack must be a positive integer.".to_string())?;
        if starting_stack == 0 {
            return Err("Starting stack must be greater than 0.".to_string());
        }
        let max_hands: u64 = input
            .max_hands
            .trim()
            .parse()
            .map_err(|_| "Max hands must be a positive integer.".to_string())?;
        if max_hands == 0 {
            return Err("Max hands must be at least 1.".to_string());
        }
        let base_seed: u64 = input
            .seed
            .trim()
            .parse()
            .map_err(|_| "Base seed must be an unsigned integer.".to_string())?;
        let sb: u64 = input
            .sb
            .trim()
            .parse()
            .map_err(|_| "Small blind must be an integer.".to_string())?;
        let bb: u64 = input
            .bb
            .trim()
            .parse()
            .map_err(|_| "Big blind must be a positive integer.".to_string())?;
        if bb == 0 || sb > bb {
            return Err("Blinds must satisfy 0 <= SB <= BB and BB > 0.".to_string());
        }
        let hands_per_level: u32 = input
            .hands_per_level
            .trim()
            .parse()
            .map_err(|_| "Hands/level must be a non-negative integer.".to_string())?;

        let selected_opps: Vec<usize> = self
            .opponent_selected
            .iter()
            .enumerate()
            .filter_map(|(i, &s)| s.then_some(i))
            .collect();

        match self.mode {
            SimMode::Duplicate1v1 | SimMode::FixedStackHands => {
                if !selected_opps.iter().any(|&i| i != self.candidate_idx) {
                    return Err("Select at least one opponent bot.".to_string());
                }
            }
            SimMode::Gauntlet => {
                if selected_opps.is_empty() {
                    return Err("Select at least one opponent for the gauntlet.".to_string());
                }
            }
            SimMode::RoundRobin => {
                if selected_opps.len() < 2 {
                    return Err("Select at least 2 participants for Round Robin.".to_string());
                }
            }
            SimMode::SitAndGo => {
                if !(2..=9).contains(&selected_opps.len()) {
                    return Err("Sit-and-Go requires between 2 and 9 selected bots.".to_string());
                }
            }
        }

        Ok(ParsedSimParams {
            pairs,
            starting_stack,
            max_hands,
            base_seed,
            sb,
            bb,
            hands_per_level,
        })
    }

    pub fn build_blind_schedule(&self, params: &ParsedSimParams) -> BlindSchedule {
        match self.preset {
            SimPreset::Hu100Bb20h | SimPreset::Deep200Bb => BlindSchedule::heads_up_100bb_20h(),
            SimPreset::Short12Bb => BlindSchedule::new(vec![
                BlindLevel {
                    hands_per_level: Some(10),
                    forced_bets: ForcedBets::blinds(50, 100),
                },
                BlindLevel {
                    hands_per_level: Some(10),
                    forced_bets: ForcedBets::blinds(100, 200),
                },
                BlindLevel {
                    hands_per_level: None,
                    forced_bets: ForcedBets::blinds(200, 400),
                },
            ]),
            SimPreset::Custom => {
                if params.hands_per_level == 0 {
                    BlindSchedule::fixed(ForcedBets::blinds(params.sb, params.bb))
                } else {
                    BlindSchedule::new(vec![
                        BlindLevel {
                            hands_per_level: Some(params.hands_per_level),
                            forced_bets: ForcedBets::blinds(params.sb, params.bb),
                        },
                        BlindLevel {
                            hands_per_level: Some(params.hands_per_level),
                            forced_bets: ForcedBets::blinds(
                                params.sb.saturating_mul(2),
                                params.bb.saturating_mul(2),
                            ),
                        },
                        BlindLevel {
                            hands_per_level: None,
                            forced_bets: ForcedBets::blinds(
                                params.sb.saturating_mul(4),
                                params.bb.saturating_mul(4),
                            ),
                        },
                    ])
                }
            }
        }
    }

    pub fn to_slint_bots(&self) -> ModelRc<SimBotItem> {
        let items: Vec<SimBotItem> = self
            .bots
            .iter()
            .enumerate()
            .map(|(i, b)| SimBotItem {
                id: SharedString::from(b.id()),
                name: SharedString::from(b.name()),
                description: SharedString::from(b.description()),
                is_core_baseline: b.is_core_baseline(),
                is_external: b.is_external(),
                selected_candidate: i == self.candidate_idx,
                selected_opponent: self.opponent_selected.get(i).copied().unwrap_or(false),
            })
            .collect();
        ModelRc::new(VecModel::from(items))
    }

    pub fn format_csv(report: &CompletedReport) -> String {
        let mut out = String::from(
            "rank,label,sub_label,matches,win_rate_pct,ci95_pct,sweep_pct,avg_hands_to_win,bb_per_100,vpip_pct,pfr_pct,af,p95_ms,p99_ms,max_ms,timeouts,warning\n",
        );
        for r in &report.rows {
            out.push_str(&format!(
                "{},\"{}\",\"{}\",{},{:.2},{:.2},{:.2},{:.1},{:.2},{:.1},{:.1},{:.2},{:.3},{:.3},{:.3},{},{}\n",
                r.rank,
                r.label,
                r.sub_label,
                r.matches,
                r.win_rate * 100.0,
                r.ci95 * 100.0,
                r.sweep_rate * 100.0,
                r.avg_hands_to_win,
                r.bb_per_100,
                r.vpip,
                r.pfr,
                r.af,
                r.p95_ms,
                r.p99_ms,
                r.max_ms,
                r.timeouts,
                r.has_warning,
            ));
        }
        out
    }

    pub fn format_markdown(report: &CompletedReport) -> String {
        let mut out = format!(
            "# Simulation Lab Report — {}\n\n- Pairs/Runs: `{}`\n- Total Hands: `{}`\n- Elapsed: `{:.2}s`\n- Cancelled: `{}`\n\n",
            report.mode.label(),
            report.total_pairs,
            report.total_hands,
            report.elapsed.as_secs_f64(),
            report.cancelled
        );
        if !report.warning_banner.is_empty() {
            out.push_str(&format!("> **Warning:** {}\n\n", report.warning_banner));
        }
        out.push_str(
            "| # | Bot / Matchup | Win % (±95% CI) | Sweep % | Avg Win H | bb/100 | VPIP / PFR / AF | p95 / p99 / max ms |\n",
        );
        out.push_str("| :- | :--- | :-: | :-: | :-: | :-: | :-: | :-: |\n");
        for r in &report.rows {
            out.push_str(&format!(
                "| {} | {} ({}) | {:.1}% ±{:.1}% | {:.1}% | {:.1} | {:+.1} | {:.0}% / {:.0}% / {:.2} | {:.2} / {:.2} / {:.2} |\n",
                r.rank,
                r.label,
                r.sub_label,
                r.win_rate * 100.0,
                r.ci95 * 100.0,
                r.sweep_rate * 100.0,
                r.avg_hands_to_win,
                r.bb_per_100,
                r.vpip,
                r.pfr,
                r.af,
                r.p95_ms,
                r.p99_ms,
                r.max_ms,
            ));
        }
        if !report.matrix_rows.is_empty() {
            out.push_str("\n## Pairwise Winrate Matrix (Row vs Column)\n\n| Bot |");
            for h in &report.matrix_headers {
                out.push_str(&format!(" {h} |"));
            }
            out.push_str("\n| :--- |");
            for _ in &report.matrix_headers {
                out.push_str(" :-: |");
            }
            out.push('\n');
            for row in &report.matrix_rows {
                out.push_str(&format!("| #{rank} {name} |", rank = row.rank, name = row.bot_name));
                for cell in &row.cells {
                    out.push_str(&format!(" {} |", cell.win_rate));
                }
                out.push('\n');
            }
        }
        out
    }
}

fn export_report_to_disk(ext: &str, content: &str) -> Result<PathBuf, String> {
    let dir = PathBuf::from("simulation_results");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create simulation_results/: {e}"))?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = dir.join(format!("sim_{ts}.{ext}"));
    fs::write(&path, content).map_err(|e| format!("Failed to write report: {e}"))?;
    Ok(path)
}

fn row_from_matchup(
    rank: usize,
    label: String,
    sub_label: String,
    m: &DuplicateMatchupSummary,
    warn_p99_ms: Option<f64>,
) -> ResultRowData {
    let sweep_rate = if m.pairs_completed == 0 {
        0.0
    } else {
        m.candidate_sweeps as f64 / m.pairs_completed as f64
    };
    let lat: LatencySummary = m.candidate_latency;
    let stats: &HudStats = &m.candidate_stats;
    let has_warning = stats.timeouts > 0
        || warn_p99_ms.is_some_and(|lim| lat.samples > 0 && lat.p99_ms() > lim);
    ResultRowData {
        rank,
        label,
        sub_label,
        matches: m.matches_played,
        win_rate: m.win_rate,
        ci95: m.win_rate_ci95,
        sweep_rate,
        avg_hands_to_win: m.avg_hands_to_win_candidate,
        bb_per_100: m.bb_per_100,
        vpip: stats.vpip_pct(),
        pfr: stats.pfr_pct(),
        af: stats.aggression_factor(),
        p95_ms: lat.p95_ms(),
        p99_ms: lat.p99_ms(),
        max_ms: lat.max_ms(),
        timeouts: stats.timeouts,
        has_warning,
    }
}

fn build_warning_banner(rows: &[ResultRowData], clock: ClockMode) -> String {
    let warned = rows.iter().filter(|r| r.has_warning).count();
    if warned == 0 {
        return String::new();
    }
    let lim = clock.warn_p99_ms().unwrap_or(0.0);
    format!(
        "{warned} row(s) triggered latency/timeout warnings (p99 > {lim:.0} ms target or timeouts recorded)."
    )
}

fn aggregate_round_robin(
    names: &[String],
    matchups: &[DuplicateMatchupSummary],
    warn_p99_ms: Option<f64>,
) -> (Vec<ResultRowData>, Vec<String>, Vec<MatrixRowData>) {
    #[derive(Default)]
    struct Acc {
        matches: usize,
        wins: usize,
        draws: usize,
        pairs: usize,
        sweeps: usize,
        win_hands_sum: f64,
        bb100_sum: f64,
        stats: HudStats,
        p95_max: f64,
        p99_max: f64,
        max_max: f64,
        samples: usize,
    }

    struct PairEntry {
        win_rate: f64,
        avg_hands: f64,
        wins: usize,
        losses: usize,
        draws: usize,
    }

    let mut map: HashMap<String, Acc> = HashMap::new();
    for name in names {
        map.entry(name.clone()).or_default();
    }

    let mut pair_map: HashMap<(String, String), PairEntry> = HashMap::with_capacity(matchups.len() * 2);
    for m in matchups {
        // Candidate (A) perspective
        {
            let a = map.entry(m.candidate_name.clone()).or_default();
            a.matches += m.matches_played;
            a.wins += m.candidate_wins;
            a.draws += m.draws;
            a.pairs += m.pairs_completed;
            a.sweeps += m.candidate_sweeps;
            a.win_hands_sum += m.avg_hands_to_win_candidate * m.candidate_wins as f64;
            a.bb100_sum += m.bb_per_100;
            a.stats.merge(&m.candidate_stats);
            a.p95_max = a.p95_max.max(m.candidate_latency.p95_ms());
            a.p99_max = a.p99_max.max(m.candidate_latency.p99_ms());
            a.max_max = a.max_max.max(m.candidate_latency.max_ms());
            a.samples += m.candidate_latency.samples;
        }
        // Opponent (B) perspective
        {
            let b = map.entry(m.opponent_name.clone()).or_default();
            b.matches += m.matches_played;
            b.wins += m.opponent_wins;
            b.draws += m.draws;
            b.pairs += m.pairs_completed;
            b.sweeps += m.opponent_sweeps;
            b.win_hands_sum += m.avg_hands_to_win_opponent * m.opponent_wins as f64;
            b.bb100_sum -= m.bb_per_100;
            b.stats.merge(&m.opponent_stats);
            b.p95_max = b.p95_max.max(m.opponent_latency.p95_ms());
            b.p99_max = b.p99_max.max(m.opponent_latency.p99_ms());
            b.max_max = b.max_max.max(m.opponent_latency.max_ms());
            b.samples += m.opponent_latency.samples;
        }

        let opp_win = if m.matches_played == 0 {
            0.0
        } else {
            (m.opponent_wins as f64 + 0.5 * m.draws as f64) / m.matches_played as f64
        };
        pair_map.insert(
            (m.candidate_name.clone(), m.opponent_name.clone()),
            PairEntry {
                win_rate: m.win_rate,
                avg_hands: m.avg_hands_to_win_candidate,
                wins: m.candidate_wins,
                losses: m.opponent_wins,
                draws: m.draws,
            },
        );
        pair_map.insert(
            (m.opponent_name.clone(), m.candidate_name.clone()),
            PairEntry {
                win_rate: opp_win,
                avg_hands: m.avg_hands_to_win_opponent,
                wins: m.opponent_wins,
                losses: m.candidate_wins,
                draws: m.draws,
            },
        );
    }

    let mut rows: Vec<ResultRowData> = names
        .iter()
        .map(|name| {
            let a = map.get(name).expect("entry present");
            let win_rate = if a.matches == 0 {
                0.0
            } else {
                (a.wins as f64 + 0.5 * a.draws as f64) / a.matches as f64
            };
            let sweep_rate = if a.pairs == 0 {
                0.0
            } else {
                a.sweeps as f64 / a.pairs as f64
            };
            let avg_win_h = if a.wins == 0 {
                0.0
            } else {
                a.win_hands_sum / a.wins as f64
            };
            let matchup_denom = (names.len().saturating_sub(1)).max(1) as f64;
            let has_warning = a.stats.timeouts > 0
                || warn_p99_ms.is_some_and(|lim| a.samples > 0 && a.p99_max > lim);
            ResultRowData {
                rank: 0,
                label: name.clone(),
                sub_label: format!("{} wins / {} matches", a.wins, a.matches),
                matches: a.matches,
                win_rate,
                ci95: 0.0,
                sweep_rate,
                avg_hands_to_win: avg_win_h,
                bb_per_100: a.bb100_sum / matchup_denom,
                vpip: a.stats.vpip_pct(),
                pfr: a.stats.pfr_pct(),
                af: a.stats.aggression_factor(),
                p95_ms: a.p95_max,
                p99_ms: a.p99_max,
                max_ms: a.max_max,
                timeouts: a.stats.timeouts,
                has_warning,
            }
        })
        .collect();

    // Sort by primary wins (win_rate), tiebreaker = fewer avg hands to win!
    rows.sort_by(|a, b| {
        b.win_rate
            .partial_cmp(&a.win_rate)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                let ah = if a.avg_hands_to_win == 0.0 {
                    f64::INFINITY
                } else {
                    a.avg_hands_to_win
                };
                let bh = if b.avg_hands_to_win == 0.0 {
                    f64::INFINITY
                } else {
                    b.avg_hands_to_win
                };
                ah.partial_cmp(&bh).unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    for (i, r) in rows.iter_mut().enumerate() {
        r.rank = i + 1;
    }

    // Order matrix rows and columns by final standings rank.
    let ordered_names: Vec<String> = rows.iter().map(|r| r.label.clone()).collect();
    let matrix_rows: Vec<MatrixRowData> = ordered_names
        .iter()
        .enumerate()
        .map(|(r_idx, row_name)| {
            let cells = ordered_names
                .iter()
                .enumerate()
                .map(|(c_idx, col_name)| {
                    if r_idx == c_idx {
                        MatrixCellData {
                            row_index: r_idx,
                            col_index: c_idx,
                            row_name: row_name.clone(),
                            col_name: col_name.clone(),
                            win_rate: "—".to_string(),
                            avg_hands: String::new(),
                            record: String::new(),
                            win_pct_val: 50.0,
                            is_self: true,
                        }
                    } else if let Some(entry) =
                        pair_map.get(&(row_name.clone(), col_name.clone()))
                    {
                        let pct = entry.win_rate * 100.0;
                        MatrixCellData {
                            row_index: r_idx,
                            col_index: c_idx,
                            row_name: row_name.clone(),
                            col_name: col_name.clone(),
                            win_rate: format!("{pct:.1}%"),
                            avg_hands: if entry.avg_hands > 0.0 {
                                format!("{:.1}h", entry.avg_hands)
                            } else {
                                "—".to_string()
                            },
                            record: format!(
                                "{}W / {}L / {}D",
                                entry.wins, entry.losses, entry.draws
                            ),
                            win_pct_val: pct as f32,
                            is_self: false,
                        }
                    } else {
                        MatrixCellData {
                            row_index: r_idx,
                            col_index: c_idx,
                            row_name: row_name.clone(),
                            col_name: col_name.clone(),
                            win_rate: "—".to_string(),
                            avg_hands: String::new(),
                            record: "Not played".to_string(),
                            win_pct_val: -1.0,
                            is_self: false,
                        }
                    }
                })
                .collect();
            MatrixRowData {
                rank: r_idx + 1,
                bot_name: row_name.clone(),
                cells,
            }
        })
        .collect();

    (rows, ordered_names, matrix_rows)
}

fn push_report_to_ui(ui: &AppWindow, report: &CompletedReport) {
    ui.set_sim_has_results(true);
    ui.set_sim_kpi_pairs(SharedString::from(report.total_pairs.to_string()));
    ui.set_sim_kpi_hands(SharedString::from(report.total_hands.to_string()));
    ui.set_sim_kpi_elapsed(SharedString::from(format!("{:.2}s", report.elapsed.as_secs_f64())));

    let best_avg_win = report
        .rows
        .iter()
        .filter(|r| r.avg_hands_to_win > 0.0)
        .map(|r| r.avg_hands_to_win)
        .fold(f64::INFINITY, f64::min);
    ui.set_sim_kpi_best_avg_win(SharedString::from(if best_avg_win.is_finite() {
        format!("{best_avg_win:.1} h")
    } else {
        "—".to_string()
    }));

    let peak_p99 = report.rows.iter().map(|r| r.p99_ms).fold(0.0f64, f64::max);
    ui.set_sim_kpi_peak_p99(SharedString::from(if peak_p99 > 0.0 {
        format!("{peak_p99:.2} ms")
    } else {
        "—".to_string()
    }));

    let warnings = report.rows.iter().filter(|r| r.has_warning).count() as i32;
    ui.set_sim_kpi_warnings(warnings);
    ui.set_sim_warning_banner(SharedString::from(report.warning_banner.as_str()));

    let slint_rows: Vec<SimResultRow> = report
        .rows
        .iter()
        .map(|r| SimResultRow {
            rank: r.rank as i32,
            label: SharedString::from(r.label.as_str()),
            sub_label: SharedString::from(r.sub_label.as_str()),
            matches: r.matches as i32,
            win_rate: SharedString::from(format!("{:.1}%", r.win_rate * 100.0)),
            ci_label: SharedString::from(if r.ci95 > 0.0 {
                format!("±{:.1}%", r.ci95 * 100.0)
            } else {
                String::new()
            }),
            sweep_rate: SharedString::from(format!("{:.0}%", r.sweep_rate * 100.0)),
            avg_hands_to_win: SharedString::from(if r.avg_hands_to_win > 0.0 {
                format!("{:.1}", r.avg_hands_to_win)
            } else {
                "—".to_string()
            }),
            bb_per_100: SharedString::from(format!("{:+.1}", r.bb_per_100)),
            hud_summary: SharedString::from(format!(
                "{:.0}% / {:.0}% / {:.2}",
                r.vpip, r.pfr, r.af
            )),
            latency_summary: SharedString::from(format!(
                "{:.2} / {:.2} / {:.2} ms",
                r.p95_ms, r.p99_ms, r.max_ms
            )),
            has_warning: r.has_warning,
        })
        .collect();
    ui.set_sim_results(ModelRc::new(VecModel::from(slint_rows)));

    let headers: Vec<SharedString> = report
        .matrix_headers
        .iter()
        .map(|s| SharedString::from(s.as_str()))
        .collect();
    ui.set_sim_matrix_headers(ModelRc::new(VecModel::from(headers)));

    let slint_matrix_rows: Vec<SimMatrixRow> = report
        .matrix_rows
        .iter()
        .map(|row| {
            let cells: Vec<SimPairwiseCell> = row
                .cells
                .iter()
                .map(|c| SimPairwiseCell {
                    row_index: c.row_index as i32,
                    col_index: c.col_index as i32,
                    row_name: SharedString::from(c.row_name.as_str()),
                    col_name: SharedString::from(c.col_name.as_str()),
                    win_rate: SharedString::from(c.win_rate.as_str()),
                    avg_hands: SharedString::from(c.avg_hands.as_str()),
                    record: SharedString::from(c.record.as_str()),
                    win_pct_val: c.win_pct_val,
                    is_self: c.is_self,
                })
                .collect();
            SimMatrixRow {
                rank: row.rank as i32,
                bot_name: SharedString::from(row.bot_name.as_str()),
                cells: ModelRc::new(VecModel::from(cells)),
            }
        })
        .collect();
    ui.set_sim_matrix_rows(ModelRc::new(VecModel::from(slint_matrix_rows)));
    ui.set_sim_show_matrix(!report.matrix_rows.is_empty());
}

struct ActiveRun {
    rx: mpsc::Receiver<SimWorkerMsg>,
    cancel: Arc<AtomicBool>,
    started_at: Instant,
    timer: Timer,
}

/// Controller coordinating the Simulation Lab UI with a non-blocking background worker thread.
pub struct SimulationController {
    state: Rc<RefCell<SimulationState>>,
    active_run: Rc<RefCell<Option<ActiveRun>>>,
}

impl SimulationController {
    pub fn new(extra_bots: Vec<ExternalBotFactory>) -> Self {
        Self {
            state: Rc::new(RefCell::new(SimulationState::new(extra_bots))),
            active_run: Rc::new(RefCell::new(None)),
        }
    }

    pub fn bind(self, ui: &AppWindow) {
        {
            let st = self.state.borrow();
            ui.set_sim_bots(st.to_slint_bots());
            ui.set_sim_mode(st.mode as i32);
            ui.set_sim_preset(st.preset as i32);
            ui.set_sim_clock_mode(st.clock_mode as i32);
            ui.set_sim_measure_latency(st.measure_latency);
        }

        // Mode selection
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_select_mode(move |m| {
                let Some(ui) = weak.upgrade() else { return };
                let mut st = state.borrow_mut();
                st.select_mode(SimMode::from_int(m));
                ui.set_sim_mode(st.mode as i32);
                ui.set_sim_bots(st.to_slint_bots());
            });
        }

        // Preset selection
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_select_preset(move |p| {
                let Some(ui) = weak.upgrade() else { return };
                let preset = SimPreset::from_int(p);
                state.borrow_mut().select_preset(preset);
                ui.set_sim_preset(preset as i32);
                if preset != SimPreset::Custom {
                    let (stack, max_h, sb, bb, hpl) = SimulationState::preset_texts(preset);
                    ui.set_sim_stack_text(SharedString::from(stack));
                    ui.set_sim_max_hands_text(SharedString::from(max_h));
                    ui.set_sim_sb_text(SharedString::from(sb));
                    ui.set_sim_bb_text(SharedString::from(bb));
                    ui.set_sim_hands_per_level_text(SharedString::from(hpl));
                }
            });
        }

        // Clock budget selection
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_select_clock_mode(move |c| {
                let Some(ui) = weak.upgrade() else { return };
                let mode = ClockMode::from_int(c);
                state.borrow_mut().clock_mode = mode;
                ui.set_sim_clock_mode(mode as i32);
            });
        }

        // Latency toggle
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_toggle_measure_latency(move || {
                let Some(ui) = weak.upgrade() else { return };
                let mut st = state.borrow_mut();
                st.measure_latency = !st.measure_latency;
                ui.set_sim_measure_latency(st.measure_latency);
            });
        }

        // Bot selection callbacks
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_select_candidate_bot(move |idx| {
                let Some(ui) = weak.upgrade() else { return };
                let mut st = state.borrow_mut();
                st.select_candidate(idx.max(0) as usize);
                ui.set_sim_bots(st.to_slint_bots());
            });
        }
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_toggle_opponent_bot(move |idx| {
                let Some(ui) = weak.upgrade() else { return };
                let mut st = state.borrow_mut();
                st.toggle_opponent(idx.max(0) as usize);
                ui.set_sim_bots(st.to_slint_bots());
            });
        }
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_quick_select_bots(move |kind| {
                let Some(ui) = weak.upgrade() else { return };
                let mut st = state.borrow_mut();
                st.quick_select(kind);
                ui.set_sim_bots(st.to_slint_bots());
            });
        }

        // Run simulation
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            let active_run = self.active_run.clone();
            ui.on_sim_run(move |pairs_s, stack_s, max_h_s, seed_s, sb_s, bb_s, hpl_s| {
                let Some(ui) = weak.upgrade() else { return };
                if active_run.borrow().is_some() {
                    return;
                }
                let (mode, clock, measure_latency, blind_schedule, params, cand_src, opp_srcs) = {
                    let st = state.borrow();
                    let params = match st.parse_and_validate(SimFormInputs {
                        pairs: &pairs_s,
                        stack: &stack_s,
                        max_hands: &max_h_s,
                        seed: &seed_s,
                        sb: &sb_s,
                        bb: &bb_s,
                        hands_per_level: &hpl_s,
                    }) {
                        Ok(p) => p,
                        Err(msg) => {
                            ui.set_sim_status_message(SharedString::from(msg));
                            ui.set_sim_status_is_error(true);
                            return;
                        }
                    };
                    let cand_src = st.bots[st.candidate_idx].clone();
                    let opp_srcs: Vec<BotSource> = st
                        .opponent_selected
                        .iter()
                        .enumerate()
                        .filter(|&(_, &sel)| sel)
                        .map(|(i, _)| st.bots[i].clone())
                        .collect();
                    (
                        st.mode,
                        st.clock_mode,
                        st.measure_latency,
                        st.build_blind_schedule(&params),
                        params,
                        cand_src,
                        opp_srcs,
                    )
                };

                ui.set_sim_running(true);
                ui.set_sim_progress(0.0);
                ui.set_sim_progress_label(SharedString::from("Starting..."));
                ui.set_sim_status_message(SharedString::from(""));
                ui.set_sim_status_is_error(false);

                let (tx, rx) = mpsc::channel::<SimWorkerMsg>();
                let cancel = Arc::new(AtomicBool::new(false));
                let cancel_worker = cancel.clone();
                let started_at = Instant::now();
                let unit = if mode == SimMode::SitAndGo {
                    "tournaments"
                } else {
                    "pairs"
                };

                std::thread::spawn(move || {
                    let cfg = DuplicateMatchConfig {
                        starting_stack: params.starting_stack,
                        blind_schedule,
                        max_hands: params.max_hands,
                        measure_latency,
                        timeout_policy: DecisionTimeoutPolicy {
                            limit: clock.limit_duration(),
                            max_consecutive_timeouts: if clock.limit_duration().is_some() {
                                15
                            } else {
                                0
                            },
                        },
                    };
                    let warn_p99 = clock.warn_p99_ms();
                    let result = run_worker(
                        mode,
                        clock,
                        warn_p99,
                        cfg,
                        params,
                        cand_src,
                        opp_srcs,
                        &cancel_worker,
                        |p| {
                            let _ = tx.send(SimWorkerMsg::Progress(p));
                        },
                    );
                    let _ = tx.send(SimWorkerMsg::Finished(result));
                });

                let timer = Timer::default();
                let weak_poll = ui.as_weak();
                let state_poll = state.clone();
                let active_poll = active_run.clone();
                timer.start(TimerMode::Repeated, Duration::from_millis(POLL_INTERVAL_MS), move || {
                    let Some(ui) = weak_poll.upgrade() else {
                        return;
                    };
                    let mut finished_msg = None;
                    let mut latest_progress = None;
                    let started = if let Some(run) = active_poll.borrow().as_ref() {
                        while let Ok(msg) = run.rx.try_recv() {
                            match msg {
                                SimWorkerMsg::Progress(p) => latest_progress = Some(p),
                                SimWorkerMsg::Finished(res) => {
                                    finished_msg = Some(res);
                                    break;
                                }
                            }
                        }
                        run.started_at
                    } else {
                        return;
                    };

                    if let Some(p) = latest_progress {
                        let frac = if p.total == 0 {
                            0.0
                        } else {
                            p.completed as f32 / p.total as f32
                        };
                        let elapsed = started.elapsed().as_secs_f64();
                        ui.set_sim_progress(frac);
                        ui.set_sim_progress_label(SharedString::from(format!(
                            "{} / {} {} · {} hands · {:.1}s",
                            p.completed, p.total, unit, p.hands_played, elapsed
                        )));
                    }

                    if let Some(res) = finished_msg {
                        if let Some(run) = active_poll.borrow_mut().take() {
                            run.timer.stop();
                        }
                        ui.set_sim_running(false);
                        match res {
                            Ok(report) => {
                                ui.set_sim_progress(1.0);
                                ui.set_sim_progress_label(SharedString::from(if report.cancelled {
                                    "Cancelled"
                                } else {
                                    "Complete"
                                }));
                                ui.set_sim_status_message(SharedString::from(format!(
                                    "Done in {:.2}s",
                                    report.elapsed.as_secs_f64()
                                )));
                                ui.set_sim_status_is_error(false);
                                push_report_to_ui(&ui, &report);
                                state_poll.borrow_mut().last_report = Some(report);
                            }
                            Err(err) => {
                                ui.set_sim_progress_label(SharedString::from("Failed"));
                                ui.set_sim_status_message(SharedString::from(err));
                                ui.set_sim_status_is_error(true);
                            }
                        }
                    }
                });

                *active_run.borrow_mut() = Some(ActiveRun {
                    rx,
                    cancel,
                    started_at,
                    timer,
                });
            });
        }

        // Cancel simulation
        {
            let active_run = self.active_run.clone();
            ui.on_sim_cancel(move || {
                if let Some(run) = active_run.borrow().as_ref() {
                    run.cancel.store(true, Ordering::Relaxed);
                }
            });
        }

        // Export CSV / Markdown
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_export_csv(move || {
                let Some(ui) = weak.upgrade() else { return };
                let Some(report) = state.borrow().last_report.clone() else {
                    return;
                };
                match export_report_to_disk("csv", &SimulationState::format_csv(&report)) {
                    Ok(path) => {
                        ui.set_sim_status_message(SharedString::from(format!(
                            "Saved {}",
                            path.display()
                        )));
                        ui.set_sim_status_is_error(false);
                    }
                    Err(err) => {
                        ui.set_sim_status_message(SharedString::from(err));
                        ui.set_sim_status_is_error(true);
                    }
                }
            });
        }
        {
            let weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_sim_export_markdown(move || {
                let Some(ui) = weak.upgrade() else { return };
                let Some(report) = state.borrow().last_report.clone() else {
                    return;
                };
                match export_report_to_disk("md", &SimulationState::format_markdown(&report)) {
                    Ok(path) => {
                        ui.set_sim_status_message(SharedString::from(format!(
                            "Saved {}",
                            path.display()
                        )));
                        ui.set_sim_status_is_error(false);
                    }
                    Err(err) => {
                        ui.set_sim_status_message(SharedString::from(err));
                        ui.set_sim_status_is_error(true);
                    }
                }
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    mode: SimMode,
    clock: ClockMode,
    warn_p99_ms: Option<f64>,
    cfg: DuplicateMatchConfig,
    params: ParsedSimParams,
    cand_src: BotSource,
    opp_srcs: Vec<BotSource>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(SimProgress),
) -> Result<CompletedReport, String> {
    let started = Instant::now();
    match mode {
        SimMode::Duplicate1v1 => {
            let opp_src = opp_srcs
                .into_iter()
                .find(|s| s.id() != cand_src.id())
                .ok_or_else(|| "Select an opponent different from candidate.".to_string())?;
            let mut make_cand = cand_src.factory();
            let mut make_opp = opp_src.factory();
            let (m, cancelled) = run_duplicate_match(
                &cfg,
                params.pairs,
                params.base_seed,
                make_cand.as_mut(),
                make_opp.as_mut(),
                cancel,
                &mut on_progress,
            )
            .map_err(|e| e.to_string())?;
            let rows = vec![row_from_matchup(
                1,
                format!("{} vs {}", m.candidate_name, m.opponent_name),
                format!("{}W / {}L / {}D", m.candidate_wins, m.opponent_wins, m.draws),
                &m,
                warn_p99_ms,
            )];
            let warning_banner = build_warning_banner(&rows, clock);
            Ok(CompletedReport {
                mode,
                total_pairs: m.pairs_completed,
                total_hands: m.total_hands,
                elapsed: started.elapsed(),
                cancelled,
                rows,
                matrix_headers: Vec::new(),
                matrix_rows: Vec::new(),
                warning_banner,
            })
        }
        SimMode::FixedStackHands => {
            let opp_src = opp_srcs
                .into_iter()
                .find(|s| s.id() != cand_src.id())
                .ok_or_else(|| "Select an opponent different from candidate.".to_string())?;
            let mut make_cand = cand_src.factory();
            let mut make_opp = opp_src.factory();
            let (m, cancelled) = run_duplicate_hands(
                &cfg,
                params.pairs,
                params.base_seed,
                make_cand.as_mut(),
                make_opp.as_mut(),
                cancel,
                &mut on_progress,
            )
            .map_err(|e| e.to_string())?;
            let rows = vec![row_from_matchup(
                1,
                format!("{} vs {}", m.candidate_name, m.opponent_name),
                format!("Fixed-stack {} hand pairs", m.pairs_completed),
                &m,
                warn_p99_ms,
            )];
            let warning_banner = build_warning_banner(&rows, clock);
            Ok(CompletedReport {
                mode,
                total_pairs: m.pairs_completed,
                total_hands: m.total_hands,
                elapsed: started.elapsed(),
                cancelled,
                rows,
                matrix_headers: Vec::new(),
                matrix_rows: Vec::new(),
                warning_banner,
            })
        }
        SimMode::Gauntlet => {
            let mut make_cand = cand_src.factory();
            let mut opp_factories: Vec<Box<dyn FnMut() -> Box<dyn Bot>>> =
                opp_srcs.iter().map(BotSource::factory).collect();
            let series = run_duplicate_gauntlet(
                &cfg,
                params.pairs,
                params.base_seed,
                make_cand.as_mut(),
                &mut opp_factories,
                cancel,
                &mut on_progress,
            )
            .map_err(|e| e.to_string())?;
            let total_pairs: usize = series.matchups.iter().map(|m| m.pairs_completed).sum();
            let total_hands: u64 = series.matchups.iter().map(|m| m.total_hands).sum();
            let mut rows: Vec<ResultRowData> = series
                .matchups
                .iter()
                .map(|m| {
                    row_from_matchup(
                        0,
                        format!("vs {}", m.opponent_name),
                        format!("{}W / {}L / {}D", m.candidate_wins, m.opponent_wins, m.draws),
                        m,
                        warn_p99_ms,
                    )
                })
                .collect();
            rows.sort_by(|a, b| {
                b.win_rate
                    .partial_cmp(&a.win_rate)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            for (i, r) in rows.iter_mut().enumerate() {
                r.rank = i + 1;
            }
            let warning_banner = build_warning_banner(&rows, clock);
            Ok(CompletedReport {
                mode,
                total_pairs,
                total_hands,
                elapsed: series.elapsed,
                cancelled: series.cancelled,
                rows,
                matrix_headers: Vec::new(),
                matrix_rows: Vec::new(),
                warning_banner,
            })
        }
        SimMode::RoundRobin => {
            let names: Vec<String> = opp_srcs.iter().map(|s| s.name().to_string()).collect();
            let mut factories: Vec<Box<dyn FnMut() -> Box<dyn Bot>>> =
                opp_srcs.iter().map(BotSource::factory).collect();
            let series = run_round_robin(
                &cfg,
                params.pairs,
                params.base_seed,
                &mut factories,
                cancel,
                &mut on_progress,
            )
            .map_err(|e| e.to_string())?;
            let total_pairs: usize = series.matchups.iter().map(|m| m.pairs_completed).sum();
            let total_hands: u64 = series.matchups.iter().map(|m| m.total_hands).sum();
            let (rows, ordered_headers, matrix_rows) =
                aggregate_round_robin(&names, &series.matchups, warn_p99_ms);
            let warning_banner = build_warning_banner(&rows, clock);
            Ok(CompletedReport {
                mode,
                total_pairs,
                total_hands,
                elapsed: series.elapsed,
                cancelled: series.cancelled,
                rows,
                matrix_headers: ordered_headers,
                matrix_rows,
                warning_banner,
            })
        }
        SimMode::SitAndGo => {
            let names: Vec<String> = opp_srcs.iter().map(|s| s.name().to_string()).collect();
            let seat_count = names.len();
            let (summary, cancelled) = run_batch(
                params.base_seed,
                params.pairs,
                |_| TableConfig {
                    variant: TexasHoldem::no_limit(),
                    player_names: names.clone(),
                    starting_stack: params.starting_stack,
                    blind_schedule: cfg.blind_schedule.clone(),
                },
                |_| opp_srcs.iter().map(|s| (s.factory())()).collect(),
                cancel,
                &mut on_progress,
            )
            .map_err(|e| e.to_string())?;

            let mut rows: Vec<ResultRowData> = (0..seat_count)
                .map(|i| {
                    let wins = summary.wins_by_seat[i];
                    let win_rate = wins as f64 / summary.tournaments_run.max(1) as f64;
                    ResultRowData {
                        rank: 0,
                        label: names[i].clone(),
                        sub_label: format!(
                            "Avg finish {:.2} / {}",
                            summary.average_finish_by_seat[i], seat_count
                        ),
                        matches: summary.tournaments_run,
                        win_rate,
                        ci95: 0.0,
                        sweep_rate: win_rate,
                        avg_hands_to_win: 0.0,
                        bb_per_100: 0.0,
                        vpip: 0.0,
                        pfr: 0.0,
                        af: 0.0,
                        p95_ms: 0.0,
                        p99_ms: 0.0,
                        max_ms: 0.0,
                        timeouts: 0,
                        has_warning: false,
                    }
                })
                .collect();
            rows.sort_by(|a, b| {
                b.win_rate
                    .partial_cmp(&a.win_rate)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            for (i, r) in rows.iter_mut().enumerate() {
                r.rank = i + 1;
            }
            Ok(CompletedReport {
                mode,
                total_pairs: summary.tournaments_run,
                total_hands: summary.total_hands,
                elapsed: started.elapsed(),
                cancelled,
                rows,
                matrix_headers: Vec::new(),
                matrix_rows: Vec::new(),
                warning_banner: String::new(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sit_and_go_cancelled_before_first_tournament_returns_empty_report() {
        let st = SimulationState::new(Vec::new());
        let params = ParsedSimParams {
            pairs: 100,
            starting_stack: 1_000,
            max_hands: 1_000,
            base_seed: 1,
            sb: 50,
            bb: 100,
            hands_per_level: 20,
        };
        let report = run_worker(
            SimMode::SitAndGo,
            ClockMode::Off,
            None,
            DuplicateMatchConfig::default(),
            params,
            st.bots[0].clone(),
            st.bots[..3].to_vec(),
            &AtomicBool::new(true),
            |_| {},
        )
        .expect("cancelled run still yields a report");

        assert!(report.cancelled);
        assert_eq!(report.total_pairs, 0);
        assert_eq!(report.rows.len(), 3);
    }

    #[test]
    fn default_state_selects_core_five_baselines() {
        let state = SimulationState::new(vec![]);
        let selected_count = state.opponent_selected.iter().filter(|&&s| s).count();
        assert_eq!(selected_count, 5);
        assert_eq!(state.mode, SimMode::Gauntlet);
        assert_eq!(state.preset, SimPreset::Hu100Bb20h);
        assert_eq!(state.clock_mode, ClockMode::Uploaded5s);
    }

    #[test]
    fn validation_rejects_bad_inputs_and_empty_rosters() {
        let mut state = SimulationState::new(vec![]);
        let valid = SimFormInputs {
            pairs: "10",
            stack: "10000",
            max_hands: "1000",
            seed: "42",
            sb: "50",
            bb: "100",
            hands_per_level: "20",
        };
        assert!(
            state
                .parse_and_validate(SimFormInputs { pairs: "0", ..valid })
                .is_err()
        );
        assert!(
            state
                .parse_and_validate(SimFormInputs { sb: "150", ..valid })
                .is_err()
        );
        state.quick_select(2); // clear
        assert!(state.parse_and_validate(valid).is_err());
        state.quick_select(0); // core 5
        assert!(state.parse_and_validate(valid).is_ok());
    }

    #[test]
    fn external_bots_appear_first_and_are_selected_as_default_candidate() {
        let ext = ExternalBotFactory {
            id: "ext-test",
            name: "Ext Test Bot",
            description: "Custom plug-in",
            build: || BotKind::CallingStation.build(),
        };
        let state = SimulationState::new(vec![ext]);
        assert!(state.bots[0].is_external());
        assert_eq!(state.candidate_idx, 0);
        assert_eq!(state.bots[0].name(), "Ext Test Bot");
    }

    #[test]
    fn csv_and_markdown_exports_include_headers_and_rows() {
        let report = CompletedReport {
            mode: SimMode::Gauntlet,
            total_pairs: 10,
            total_hands: 600,
            elapsed: Duration::from_secs(1),
            cancelled: false,
            rows: vec![ResultRowData {
                rank: 1,
                label: "vs Station Bot".into(),
                sub_label: "18W / 2L / 0D".into(),
                matches: 20,
                win_rate: 0.9,
                ci95: 0.05,
                sweep_rate: 0.8,
                avg_hands_to_win: 42.5,
                bb_per_100: 120.0,
                vpip: 45.0,
                pfr: 30.0,
                af: 2.5,
                p95_ms: 0.4,
                p99_ms: 0.9,
                max_ms: 2.1,
                timeouts: 0,
                has_warning: false,
            }],
            matrix_headers: vec![],
            matrix_rows: vec![],
            warning_banner: String::new(),
        };
        let csv = SimulationState::format_csv(&report);
        assert!(csv.contains("avg_hands_to_win"));
        assert!(csv.contains("vs Station Bot"));
        let md = SimulationState::format_markdown(&report);
        assert!(md.contains("Simulation Lab Report"));
        assert!(md.contains("42.5"));
    }

    #[test]
    fn round_robin_builds_ranked_square_winrate_matrix() {
        let names = vec!["Alpha".to_string(), "Beta".to_string(), "Gamma".to_string()];
        let make_matchup = |a: &str, b: &str, a_wins: usize, b_wins: usize, a_h: f64, b_h: f64| {
            let total = a_wins + b_wins;
            DuplicateMatchupSummary {
                candidate_name: a.to_string(),
                opponent_name: b.to_string(),
                pairs_completed: total / 2,
                matches_played: total,
                candidate_wins: a_wins,
                opponent_wins: b_wins,
                draws: 0,
                candidate_sweeps: a_wins / 2,
                opponent_sweeps: b_wins / 2,
                splits: 0,
                win_rate: a_wins as f64 / total as f64,
                win_rate_ci95: 0.0,
                avg_hands_to_win_candidate: a_h,
                avg_hands_to_win_opponent: b_h,
                total_hands: 200,
                bb_per_100: 0.0,
                bb_per_100_ci95: 0.0,
                candidate_stats: HudStats::default(),
                opponent_stats: HudStats::default(),
                candidate_latency: LatencySummary::default(),
                opponent_latency: LatencySummary::default(),
            }
        };
        // Beta beats everyone (80% vs Alpha, 90% vs Gamma), Alpha beats Gamma (70%).
        let matchups = vec![
            make_matchup("Alpha", "Beta", 2, 8, 30.0, 22.0),
            make_matchup("Alpha", "Gamma", 7, 3, 25.0, 40.0),
            make_matchup("Beta", "Gamma", 9, 1, 18.0, 50.0),
        ];
        let (rows, headers, matrix_rows) = aggregate_round_robin(&names, &matchups, None);
        assert_eq!(headers, vec!["Beta", "Alpha", "Gamma"]);
        assert_eq!(rows.len(), 3);
        assert_eq!(matrix_rows.len(), 3);
        for (r, mrow) in matrix_rows.iter().enumerate() {
            assert_eq!(mrow.rank, r + 1);
            assert_eq!(mrow.cells.len(), 3);
            assert!(mrow.cells[r].is_self);
            assert_eq!(mrow.cells[r].win_rate, "—");
        }
        // Beta (#1, idx 0) vs Alpha (#2, idx 1) = 80.0%, and Alpha vs Beta = 20.0%
        assert_eq!(matrix_rows[0].cells[1].win_rate, "80.0%");
        assert_eq!(matrix_rows[0].cells[1].record, "8W / 2L / 0D");
        assert_eq!(matrix_rows[1].cells[0].win_rate, "20.0%");
        assert_eq!(matrix_rows[1].cells[0].record, "2W / 8L / 0D");
    }
}
