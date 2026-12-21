pub mod deal_intro;
pub mod payouts;
pub mod showdown;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use poker_bots::{
    CallingStationBot, EquitySharkBot, LlmDecision, LlmPersona, LlmStreamUpdate, ManiacBot,
    NitBot, OpenRouterRequest, PushFoldBot, RandomBot, TightAggressiveBot, TiltBot, TrapperBot,
    decide_with_openrouter, resolve_api_key,
};
use poker_engine::{
    BlindKind, BlindLevel, BlindSchedule, Bot, ForcedBets, GameEvent, LegalActions, PlayerAction,
    PlayerView, SeatStatus, Street, Table, TableConfig, TablePhase, TexasHoldem,
};
use rand::{RngCore, SeedableRng};
use rand::rngs::StdRng;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::audio::{SoundCue, SoundEngine};
use crate::models::card::{
    card_to_slint, card_to_slint_highlighted, empty_card_slot, format_card_pretty,
};
use crate::models::options::{GameOptions, PayoutPacing, ShuffleStyle, SoundVolume, UiScale};
use crate::models::seat::{DEFAULT_STARTING_CHIPS, SeatRole, SeatRoster};
use crate::screens::active_table::deal_intro::{
    BoardRevealSequencer, DealIntroSequencer, build_table_markers,
};
use crate::screens::active_table::payouts::{
    PotDescriptor, PotKind, SeatNetOutcome, compute_seat_net_outcomes, describe_pots,
};
use crate::screens::active_table::showdown::{
    ActiveFrameKind, HandResolutionSequencer, ShowdownEntry, StageBannerState,
    WinnerSpotlightState,
};
use crate::{
    AppWindow, BoardRevealCardData, CardData, DealingCardData, DeckPoseData, FlyingChipData,
    LlmThoughtItem, PotData, ShowdownHandData, TableMarkerData,
};

const RESOLUTION_FRAME_INTERVAL_MS: u64 = 16;
const MAX_HAND_LOG_ENTRIES: usize = 200;
const MAX_LLM_THOUGHT_HISTORY: usize = 30;

fn default_blind_schedule() -> BlindSchedule {
    BlindSchedule::new(vec![
        BlindLevel {
            hands_per_level: Some(8),
            forced_bets: ForcedBets::blinds(10, 20),
        },
        BlindLevel {
            hands_per_level: Some(8),
            forced_bets: ForcedBets::with_ante(25, 50, 5),
        },
        BlindLevel {
            hands_per_level: Some(8),
            forced_bets: ForcedBets::with_ante(50, 100, 10),
        },
        BlindLevel {
            hands_per_level: None,
            forced_bets: ForcedBets::with_ante(100, 200, 25),
        },
    ])
}

fn build_bot_for_role(role: SeatRole, name: &str) -> Option<Box<dyn Bot>> {
    match role {
        SeatRole::Human | SeatRole::Empty | SeatRole::BotLlm => None,
        SeatRole::BotTight => Some(Box::new(TightAggressiveBot::new(name))),
        SeatRole::BotManiac => Some(Box::new(ManiacBot::new(name))),
        SeatRole::BotStation => Some(Box::new(CallingStationBot::new(name))),
        SeatRole::BotRandom => Some(Box::new(RandomBot::new(name))),
        SeatRole::BotNit => Some(Box::new(NitBot::new(name))),
        SeatRole::BotTrapper => Some(Box::new(TrapperBot::new(name))),
        SeatRole::BotShark => Some(Box::new(EquitySharkBot::new(name))),
        SeatRole::BotShover => Some(Box::new(PushFoldBot::new(name))),
        SeatRole::BotTilt => Some(Box::new(TiltBot::new(name))),
    }
}

#[derive(Debug, Clone)]
struct LlmSeatConfig {
    model_id: String,
    persona: LlmPersona,
}

#[derive(Debug, Clone)]
pub struct LlmThoughtEntry {
    pub header: String,
    pub speaker: String,
    pub model: String,
    pub action_label: String,
    pub final_thought: String,
    pub reasoning: String,
    pub is_fallback: bool,
}

#[derive(Debug, Clone, Default)]
pub struct LlmThinkingState {
    pub visible: bool,
    pub speaker: String,
    pub model: String,
    pub action_label: String,
    pub final_thought: String,
    pub reasoning: String,
    pub streaming: bool,
    pub inspector_open: bool,
    pub history: Vec<LlmThoughtEntry>,
    pub history_version: u64,
}

impl LlmThinkingState {
    pub fn clear_current(&mut self) {
        self.visible = false;
        self.speaker.clear();
        self.model.clear();
        self.action_label.clear();
        self.final_thought.clear();
        self.reasoning.clear();
        self.streaming = false;
    }

    pub fn clear_all(&mut self) {
        self.clear_current();
        self.inspector_open = false;
        self.history.clear();
        self.history_version = self.history_version.wrapping_add(1);
    }

    pub fn push_history(&mut self, entry: LlmThoughtEntry) {
        self.history.insert(0, entry);
        if self.history.len() > MAX_LLM_THOUGHT_HISTORY {
            self.history.truncate(MAX_LLM_THOUGHT_HISTORY);
        }
        self.history_version = self.history_version.wrapping_add(1);
    }
}

fn format_llm_action_label(action: PlayerAction) -> String {
    match action {
        PlayerAction::Fold => "Fold".to_string(),
        PlayerAction::Check => "Check".to_string(),
        PlayerAction::Call => "Call".to_string(),
        PlayerAction::Bet(a) => format!("Bet ${a}"),
        PlayerAction::Raise(to) => format!("Raise ${to}"),
    }
}

/// Pure Rust controller state for the Active Table screen (unit-testable without Slint).
pub struct ActiveTableState {
    table: Option<Table<TexasHoldem>>,
    bots: Vec<Option<Box<dyn Bot>>>,
    llm_seats: Vec<Option<LlmSeatConfig>>,
    turn_generation: u64,
    llm_in_flight_gen: Option<u64>,
    llm_thinking: LlmThinkingState,
    rng: StdRng,
    options: Rc<RefCell<GameOptions>>,
    hand_log: Vec<String>,
    hand_log_version: u64,
    seat_statuses: Vec<String>,
    viewer_seat: Option<usize>,
    hand_awards: Vec<(usize, Vec<(usize, u64)>)>,
    hand_showdowns: Vec<ShowdownEntry>,
    seat_net_outcomes: Vec<Option<SeatNetOutcome>>,
    selected_pot: Option<usize>,
    sb_seat: Option<usize>,
    bb_seat: Option<usize>,
    dealt_seats: Vec<usize>,
    deal_intro: DealIntroSequencer,
    board_reveal: BoardRevealSequencer,
    resolution: HandResolutionSequencer,
    pending_sounds: Vec<SoundCue>,
}

impl ActiveTableState {
    pub fn new(options: Rc<RefCell<GameOptions>>) -> Self {
        Self {
            table: None,
            bots: Vec::new(),
            llm_seats: Vec::new(),
            turn_generation: 0,
            llm_in_flight_gen: None,
            llm_thinking: LlmThinkingState::default(),
            rng: StdRng::from_os_rng(),
            options,
            hand_log: Vec::new(),
            hand_log_version: 0,
            seat_statuses: Vec::new(),
            viewer_seat: None,
            hand_awards: Vec::new(),
            hand_showdowns: Vec::new(),
            seat_net_outcomes: Vec::new(),
            selected_pot: None,
            sb_seat: None,
            bb_seat: None,
            dealt_seats: Vec::new(),
            deal_intro: DealIntroSequencer::default(),
            board_reveal: BoardRevealSequencer::default(),
            resolution: HandResolutionSequencer::default(),
            pending_sounds: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn with_seed(seed: u64, options: Rc<RefCell<GameOptions>>) -> Self {
        Self {
            table: None,
            bots: Vec::new(),
            llm_seats: Vec::new(),
            turn_generation: 0,
            llm_in_flight_gen: None,
            llm_thinking: LlmThinkingState::default(),
            rng: StdRng::seed_from_u64(seed),
            options,
            hand_log: Vec::new(),
            hand_log_version: 0,
            seat_statuses: Vec::new(),
            viewer_seat: None,
            hand_awards: Vec::new(),
            hand_showdowns: Vec::new(),
            seat_net_outcomes: Vec::new(),
            selected_pot: None,
            sb_seat: None,
            bb_seat: None,
            dealt_seats: Vec::new(),
            deal_intro: DealIntroSequencer::default(),
            board_reveal: BoardRevealSequencer::default(),
            resolution: HandResolutionSequencer::default(),
            pending_sounds: Vec::new(),
        }
    }

    /// Drains all queued sound cues from table events and active animation sequencers.
    pub fn drain_sounds(&mut self) -> Vec<SoundCue> {
        let mut out = std::mem::take(&mut self.pending_sounds);
        out.extend(self.deal_intro.drain_sounds());
        out.extend(self.board_reveal.drain_sounds());
        out.extend(self.resolution.drain_sounds());
        out
    }

    /// Starts a fresh Sit-and-Go tournament using the configured `roster`, and deals Hand #1.
    pub fn start_new_session(&mut self, roster: &mut SeatRoster) {
        let player_names: Vec<String> = roster.seats().iter().map(|s| s.name.clone()).collect();
        let bots: Vec<Option<Box<dyn Bot>>> = roster
            .seats()
            .iter()
            .map(|s| build_bot_for_role(s.role, &s.name))
            .collect();
        let llm_seats: Vec<Option<LlmSeatConfig>> = roster
            .seats()
            .iter()
            .map(|s| {
                if s.role.is_llm() {
                    Some(LlmSeatConfig {
                        model_id: s.llm_model_id.clone(),
                        persona: s.llm_persona,
                    })
                } else {
                    None
                }
            })
            .collect();

        let config = TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names,
            starting_stack: DEFAULT_STARTING_CHIPS as u64,
            blind_schedule: default_blind_schedule(),
        };

        let Ok(table) = Table::new(config) else {
            return;
        };

        self.seat_statuses = vec![String::new(); bots.len()];
        self.seat_net_outcomes = vec![None; bots.len()];
        self.viewer_seat = bots
            .iter()
            .zip(llm_seats.iter())
            .position(|(b, l)| b.is_none() && l.is_none());
        self.bots = bots;
        self.llm_seats = llm_seats;
        self.turn_generation = self.turn_generation.wrapping_add(1);
        self.llm_in_flight_gen = None;
        self.llm_thinking.clear_all();
        self.table = Some(table);
        self.hand_log.clear();
        self.hand_log_version = self.hand_log_version.wrapping_add(1);
        self.hand_awards.clear();
        self.hand_showdowns.clear();
        self.selected_pot = None;
        self.sb_seat = None;
        self.bb_seat = None;
        self.dealt_seats.clear();
        self.deal_intro.clear();
        self.board_reveal.clear();
        self.resolution.clear();
        self.turn_generation = self.turn_generation.wrapping_add(1);
        self.llm_in_flight_gen = None;
        self.llm_thinking.clear_current();

        self.start_next_hand(roster);
    }

    /// Starts the next hand, or restarts a fresh tournament if the current one has finished.
    pub fn start_next_hand(&mut self, roster: &mut SeatRoster) {
        if matches!(self.phase(), Some(TablePhase::Finished { .. })) {
            self.start_new_session(roster);
            return;
        }

        let Some(table) = self.table.as_mut() else {
            return;
        };
        if table.phase() != TablePhase::BetweenHands {
            return;
        }

        for status in &mut self.seat_statuses {
            status.clear();
        }
        for outcome in &mut self.seat_net_outcomes {
            *outcome = None;
        }
        self.hand_awards.clear();
        self.hand_showdowns.clear();
        self.selected_pot = None;
        self.sb_seat = None;
        self.bb_seat = None;
        self.dealt_seats.clear();
        self.deal_intro.clear();
        self.board_reveal.clear();
        self.resolution.clear();
        self.turn_generation = self.turn_generation.wrapping_add(1);
        self.llm_in_flight_gen = None;
        self.llm_thinking.clear_current();

        if let Ok(events) = table.start_hand(&mut self.rng) {
            self.ingest_events(&events);
            self.refresh_viewer_seat();
            if let Some(table) = self.table.as_ref()
                && !self.dealt_seats.is_empty()
                && matches!(table.phase(), TablePhase::AwaitingAction(_))
            {
                let shuffle_style = self.options.borrow().shuffle_style;
                self.deal_intro.start(
                    table.dealer(),
                    &self.dealt_seats,
                    table.seats().len(),
                    self.viewer_seat,
                    shuffle_style,
                );
            }
            self.sync_roster(roster);
        }
    }

    /// Toggles inspection of a specific pot pill (clicking the active one closes it).
    pub fn toggle_select_pot(&mut self, pot_index: usize, roster: &mut SeatRoster) {
        if self.selected_pot == Some(pot_index) {
            self.selected_pot = None;
        } else {
            let count = self.pot_descriptors().len();
            if pot_index < count {
                self.selected_pot = Some(pot_index);
            }
        }
        self.sync_roster(roster);
    }

    pub fn selected_pot_index(&self) -> i32 {
        self.selected_pot.map_or(-1, |idx| idx as i32)
    }

    /// Returns `true` if any timed table animation (deal intro, board reveal, or showdown/payout) is playing.
    pub fn is_animating(&self) -> bool {
        self.deal_intro.is_active()
            || self.board_reveal.is_active()
            || self.resolution.is_animating()
    }

    pub fn is_deal_intro_active(&self) -> bool {
        self.deal_intro.is_active()
    }

    pub fn is_board_reveal_active(&self) -> bool {
        self.board_reveal.is_active()
    }

    /// Advances the active timed animation by `dt_secs` in strict sequence:
    /// `deal_intro` -> `board_reveal` -> `resolution`.
    ///
    /// Returns `(still_running, discrete_state_changed)` so the 60 FPS timer can
    /// perform a minimal in-place animation update when `discrete_state_changed` is `false`.
    pub fn tick_animations(&mut self, dt_secs: f32, roster: &mut SeatRoster) -> (bool, bool) {
        if self.deal_intro.is_active() {
            let prev_picked_up = self.deal_intro.hands_picked_up();
            self.deal_intro.tick(dt_secs);
            let deal_finished = !self.deal_intro.is_active();
            let hands_just_picked_up = !prev_picked_up && self.deal_intro.hands_picked_up();
            let discrete_changed = deal_finished || hands_just_picked_up;
            if discrete_changed {
                self.sync_roster(roster);
            }
            return (self.is_animating(), discrete_changed);
        }

        if self.board_reveal.is_active() {
            let (_, board_changed) = self.board_reveal.tick(dt_secs);
            if board_changed {
                self.sync_roster(roster);
            }
            return (self.is_animating(), board_changed);
        }

        let prev_res_key = self.resolution.discrete_state_key();
        let still_running = self.resolution.tick(dt_secs);
        let res_changed = self.resolution.discrete_state_key() != prev_res_key;

        if res_changed {
            self.sync_roster(roster);
        }

        (still_running, res_changed)
    }

    pub fn active_frame_kind(&self) -> ActiveFrameKind {
        self.resolution.active_frame_kind()
    }

    /// Speeds up (1st click) or finishes (2nd click) the round-start shuffle & deal animation,
    /// or finishes an in-flight board reveal on click.
    pub fn speed_up_deal_on_click(&mut self, roster: &mut SeatRoster) -> bool {
        let handled = if self.deal_intro.is_active() {
            self.deal_intro.speed_up_on_click()
        } else if self.board_reveal.is_active() {
            self.board_reveal.finish_immediately();
            true
        } else {
            false
        };
        if handled {
            self.sync_roster(roster);
        }
        handled
    }

    /// Advances past a click prompt or skips the current timed resolution stage by one step.
    pub fn advance_resolution_on_click(&mut self, roster: &mut SeatRoster) -> bool {
        let advanced = self.resolution.advance_on_click();
        if advanced {
            self.sync_roster(roster);
        }
        advanced
    }

    /// Applies a pacing change immediately to any ongoing showdown/payout timeline.
    pub fn apply_pacing_change(&mut self, pacing: PayoutPacing, roster: &mut SeatRoster) {
        self.resolution.set_pacing(pacing);
        self.sync_roster(roster);
    }

    /// Samples the randomized UI thinking delay for the next bot decision.
    pub fn sample_bot_delay(&mut self) -> Duration {
        self.options
            .borrow()
            .bot_think_delay
            .sample_duration(&mut self.rng)
    }

    /// Returns `true` if the currently acting seat is controlled by a synchronous built-in bot
    /// (and no deal/board reveal animation is currently in progress).
    pub fn is_bots_turn(&self) -> bool {
        if self.deal_intro.is_active() || self.board_reveal.is_active() {
            return false;
        }
        let Some(TablePhase::AwaitingAction(seat)) = self.phase() else {
            return false;
        };
        self.bots.get(seat).is_some_and(Option::is_some)
    }

    /// Returns `true` if the currently acting seat is an OpenRouter LLM bot ready to dispatch.
    pub fn is_llm_turn(&self) -> bool {
        if self.deal_intro.is_active() || self.board_reveal.is_active() {
            return false;
        }
        let Some(TablePhase::AwaitingAction(seat)) = self.phase() else {
            return false;
        };
        self.llm_seats.get(seat).is_some_and(Option::is_some)
    }

    /// Prepares an asynchronous OpenRouter LLM request for the acting LLM seat,
    /// returning `(generation, seat, view, request, seed)` if a new request should be spawned.
    pub fn begin_llm_turn(
        &mut self,
        roster: &mut SeatRoster,
    ) -> Option<(u64, usize, PlayerView, OpenRouterRequest, u64)> {
        if !self.is_llm_turn() || self.llm_in_flight_gen == Some(self.turn_generation) {
            return None;
        }
        let TablePhase::AwaitingAction(seat) = self.phase()? else {
            return None;
        };
        let cfg = self.llm_seats.get(seat)?.as_ref()?.clone();
        let table = self.table.as_ref()?;
        let view = table.player_view(seat);
        let speaker = table.seats()[seat].name.clone();
        let env_config = self.options.borrow().env_config.clone();
        let seed = self.rng.next_u64();

        self.llm_in_flight_gen = Some(self.turn_generation);
        self.llm_thinking.visible = true;
        self.llm_thinking.speaker = speaker;
        self.llm_thinking.model = cfg.model_id.clone();
        self.llm_thinking.action_label.clear();
        self.llm_thinking.final_thought.clear();
        self.llm_thinking.reasoning.clear();
        self.llm_thinking.streaming = true;
        if let Some(slot) = self.seat_statuses.get_mut(seat) {
            *slot = "Thinking...".to_string();
        }
        self.sync_roster(roster);

        Some((
            self.turn_generation,
            seat,
            view,
            OpenRouterRequest {
                model_id: cfg.model_id,
                persona: cfg.persona,
                env_config,
                ..OpenRouterRequest::default()
            },
            seed,
        ))
    }

    /// Applies an incremental live streaming update (full reasoning or final thought).
    pub fn update_llm_stream(&mut self, generation: u64, update: LlmStreamUpdate) -> bool {
        if generation != self.turn_generation || self.llm_in_flight_gen != Some(generation) {
            return false;
        }
        match update {
            LlmStreamUpdate::Reasoning(text) => self.llm_thinking.reasoning = text,
            LlmStreamUpdate::FinalThought(text) => self.llm_thinking.final_thought = text,
        }
        true
    }

    pub fn set_llm_inspector_open(&mut self, open: bool) {
        self.llm_thinking.inspector_open = open;
    }

    pub fn is_llm_inspector_open(&self) -> bool {
        self.llm_thinking.inspector_open
    }

    pub fn llm_thinking(&self) -> &LlmThinkingState {
        &self.llm_thinking
    }

    pub fn llm_thought_history_vec(&self) -> Vec<LlmThoughtItem> {
        self.llm_thinking
            .history
            .iter()
            .map(|e| LlmThoughtItem {
                header: SharedString::from(e.header.as_str()),
                speaker: SharedString::from(e.speaker.as_str()),
                model: SharedString::from(e.model.as_str()),
                action_label: SharedString::from(e.action_label.as_str()),
                final_thought: SharedString::from(e.final_thought.as_str()),
                reasoning: SharedString::from(e.reasoning.as_str()),
                is_fallback: e.is_fallback,
            })
            .collect()
    }

    /// Completes an asynchronous OpenRouter LLM turn if `generation` still matches.
    pub fn finish_llm_turn(
        &mut self,
        generation: u64,
        seat: usize,
        decision: LlmDecision,
        roster: &mut SeatRoster,
    ) -> bool {
        if generation != self.turn_generation {
            return false;
        }
        self.llm_in_flight_gen = None;
        self.llm_thinking.streaming = false;

        let action_label = format_llm_action_label(decision.action);
        self.llm_thinking.action_label = action_label.clone();

        let final_thought = if !decision.thought.is_empty() {
            decision.thought.clone()
        } else if let Some(ref note) = decision.fallback_note {
            note.clone()
        } else {
            String::new()
        };
        let reasoning = if !decision.reasoning.is_empty() {
            decision.reasoning.clone()
        } else {
            self.llm_thinking.reasoning.clone()
        };
        self.llm_thinking.final_thought = final_thought.clone();
        self.llm_thinking.reasoning = reasoning.clone();

        let name = self.seat_name(seat);
        let (hand_num, street_label) = self
            .table
            .as_ref()
            .map(|t| {
                let st = t
                    .player_view(seat)
                    .street
                    .map_or("Preflop".to_string(), |s| s.to_string());
                (t.hand_number(), st)
            })
            .unwrap_or((0, "Preflop".to_string()));

        self.llm_thinking.push_history(LlmThoughtEntry {
            header: format!("Hand #{hand_num} • {street_label}"),
            speaker: name.clone(),
            model: self.llm_thinking.model.clone(),
            action_label,
            final_thought,
            reasoning,
            is_fallback: decision.used_fallback,
        });

        if let Some(note) = decision.fallback_note {
            self.push_log(format!("⚠ {name} fallback: {note}"));
        } else if self.options.borrow().show_llm_thoughts && !decision.thought.is_empty() {
            self.push_log(format!("💭 {name}: \"{}\"", decision.thought));
        }

        let Some(table) = self.table.as_mut() else {
            return false;
        };
        if let Ok(events) = table.apply_action(seat, decision.action) {
            self.turn_generation = self.turn_generation.wrapping_add(1);
            self.ingest_events(&events);
            self.refresh_viewer_seat();
            self.sync_roster(roster);
            return true;
        }
        false
    }

    /// Executes a single bot turn if a bot is currently up to act. Returns `true` if a step ran.
    pub fn step_one_bot(&mut self, roster: &mut SeatRoster) -> bool {
        let Some(TablePhase::AwaitingAction(seat)) = self.phase() else {
            return false;
        };
        let Some(Some(bot)) = self.bots.get_mut(seat) else {
            return false;
        };
        let Some(table) = self.table.as_mut() else {
            return false;
        };

        let view = table.player_view(seat);
        let action = bot.decide(&view, &mut self.rng);
        if let Ok(events) = table.apply_action(seat, action) {
            self.turn_generation = self.turn_generation.wrapping_add(1);
            self.ingest_events(&events);
            self.refresh_viewer_seat();
            self.sync_roster(roster);
            return true;
        }
        false
    }

    /// Applies an action from the currently acting local human player.
    /// Returns `true` if the viewer seat changed (so the UI should re-hide hole cards).
    pub fn submit_human_action(&mut self, action: PlayerAction, roster: &mut SeatRoster) -> bool {
        let prev_viewer = self.viewer_seat;
        let Some(TablePhase::AwaitingAction(seat)) = self.phase() else {
            return false;
        };
        if self.bots.get(seat).is_some_and(Option::is_some)
            || self.llm_seats.get(seat).is_some_and(Option::is_some)
        {
            return false;
        }
        let Some(table) = self.table.as_mut() else {
            return false;
        };

        if let Ok(events) = table.apply_action(seat, action) {
            self.turn_generation = self.turn_generation.wrapping_add(1);
            self.ingest_events(&events);
            self.refresh_viewer_seat();
            self.sync_roster(roster);
        }
        self.viewer_seat != prev_viewer
    }

    pub fn submit_check_or_call(&mut self, roster: &mut SeatRoster) -> bool {
        let Some(legal) = self.active_human_legal_actions() else {
            return false;
        };
        let action = if legal.can_check {
            PlayerAction::Check
        } else {
            PlayerAction::Call
        };
        self.submit_human_action(action, roster)
    }

    pub fn submit_bet_or_raise(&mut self, amount: u64, roster: &mut SeatRoster) -> bool {
        let Some(legal) = self.active_human_legal_actions() else {
            return false;
        };
        let action = if let Some(r) = legal.bet_range {
            PlayerAction::Bet(amount.clamp(r.min, r.max))
        } else if let Some(r) = legal.raise_range {
            PlayerAction::Raise(amount.clamp(r.min, r.max))
        } else {
            return false;
        };
        self.submit_human_action(action, roster)
    }

    pub fn phase(&self) -> Option<TablePhase> {
        self.table.as_ref().map(Table::phase)
    }

    pub fn active_human_legal_actions(&self) -> Option<LegalActions> {
        if self.deal_intro.is_active() || self.board_reveal.is_active() {
            return None;
        }
        let table = self.table.as_ref()?;
        let TablePhase::AwaitingAction(seat) = table.phase() else {
            return None;
        };
        if self.bots.get(seat).is_some_and(Option::is_some)
            || self.llm_seats.get(seat).is_some_and(Option::is_some)
        {
            return None;
        }
        table.legal_actions(seat)
    }

    pub fn headline(&self) -> String {
        let Some(table) = self.table.as_ref() else {
            return "Texas Hold'em".to_string();
        };
        if let TablePhase::Finished { winner } = table.phase() {
            let name = &table.seats()[winner].name;
            return format!("Tournament Winner: {name}");
        }
        let blinds = table.current_blinds();
        if blinds.ante > 0 {
            format!(
                "Hand #{} • Blinds ${}/${} (Ante ${})",
                table.hand_number(),
                blinds.small_blind,
                blinds.big_blind,
                blinds.ante
            )
        } else {
            format!(
                "Hand #{} • Blinds ${}/${}",
                table.hand_number(),
                blinds.small_blind,
                blinds.big_blind
            )
        }
    }

    pub fn pot_amount(&self) -> i32 {
        let Some(table) = self.table.as_ref() else {
            return 0;
        };
        let viewer = self.viewer_seat.unwrap_or(0);
        let total: u64 = table
            .player_view(viewer)
            .pots
            .iter()
            .map(|p| p.amount)
            .sum();
        total as i32
    }

    pub fn pot_descriptors(&self) -> Vec<PotDescriptor> {
        let Some(table) = self.table.as_ref() else {
            return Vec::new();
        };
        let viewer = self.viewer_seat.unwrap_or(0);
        let view = table.player_view(viewer);
        let names: Vec<String> = table.seats().iter().map(|s| s.name.clone()).collect();
        let hand_finished = !matches!(table.phase(), TablePhase::AwaitingAction(_));
        let any_all_in = view.seats.iter().any(|s| s.status == SeatStatus::AllIn);
        let non_folded_seats: Vec<usize> = view
            .seats
            .iter()
            .filter(|s| matches!(s.status, SeatStatus::Active | SeatStatus::AllIn))
            .map(|s| s.seat)
            .collect();
        describe_pots(
            &view.pots,
            &names,
            &self.hand_awards,
            hand_finished,
            any_all_in,
            &non_folded_seats,
        )
    }

    pub fn pots_vec(&self) -> Vec<PotData> {
        let descriptors = self.pot_descriptors();
        self.resolution.to_slint_pots(&descriptors, self.selected_pot)
    }

    pub fn flying_chips_vec(&self) -> Vec<FlyingChipData> {
        let seat_count = self.table.as_ref().map_or(0, |t| t.seats().len());
        self.resolution.flying_chips(seat_count)
    }

    pub fn showdown_hands_vec(&self) -> Vec<ShowdownHandData> {
        if self.board_reveal.is_active() {
            return Vec::new();
        }
        let seat_count = self.table.as_ref().map_or(0, |t| t.seats().len());
        self.resolution.showdown_hands(seat_count)
    }

    pub fn table_markers_vec(&self) -> Vec<TableMarkerData> {
        let Some(table) = self.table.as_ref() else {
            return Vec::new();
        };
        build_table_markers(
            table.dealer(),
            self.sb_seat,
            self.bb_seat,
            table.seats().len(),
        )
    }

    pub fn deck_pose(&self) -> DeckPoseData {
        self.deal_intro.deck_pose()
    }

    pub fn board_slots_opacity(&self) -> f32 {
        self.deal_intro.board_slots_opacity()
    }

    pub fn dealing_cards_vec(&self) -> Vec<DealingCardData> {
        self.deal_intro.dealing_cards()
    }

    pub fn board_reveal_cards_vec(&self) -> Vec<BoardRevealCardData> {
        self.board_reveal.flying_cards()
    }

    pub fn community_cards_vec(&self) -> Vec<CardData> {
        let board = self
            .table
            .as_ref()
            .map(|t| t.player_view(self.viewer_seat.unwrap_or(0)).board)
            .unwrap_or_default();
        let visible_count = self.board_reveal.visible_board_count(board.len());
        let highlights = if self.board_reveal.is_active() {
            [(0, 0); 5]
        } else {
            self.resolution.board_highlights()
        };

        let mut cards = Vec::with_capacity(5);
        for (i, &(hl_kind, tier)) in highlights.iter().enumerate() {
            if i < visible_count
                && let Some(&card) = board.get(i)
            {
                cards.push(card_to_slint_highlighted(card, true, true, hl_kind, tier));
            } else {
                cards.push(empty_card_slot());
            }
        }
        cards
    }

    pub fn hand_log_version(&self) -> u64 {
        self.hand_log_version
    }

    pub fn hand_log_vec(&self) -> Vec<SharedString> {
        self.hand_log.iter().map(SharedString::from).collect()
    }

    pub fn stage_banner(&self) -> StageBannerState {
        if self.board_reveal.is_active() {
            return StageBannerState::default();
        }
        self.resolution.stage_banner()
    }

    pub fn winner_spotlight(&self) -> WinnerSpotlightState {
        let names: Vec<String> = self
            .table
            .as_ref()
            .map(|t| t.seats().iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        self.resolution.winner_spotlight(&names)
    }

    pub fn payout_banner(&self) -> (String, i32) {
        let names: Vec<String> = self
            .table
            .as_ref()
            .map(|t| t.seats().iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        self.resolution.payout_banner(&names)
    }

    #[cfg(test)]
    pub fn seat_net_outcomes(&self) -> &[Option<SeatNetOutcome>] {
        &self.seat_net_outcomes
    }

    pub fn hole_dock(&self) -> (bool, String, CardData, CardData) {
        // Hide the bottom hole dock until `PickUpHands` finishes, or while enlarged showdown cards are on the felt.
        if !self.deal_intro.hands_picked_up() || self.resolution.has_showdown_cards() {
            return (false, String::new(), empty_card_slot(), empty_card_slot());
        }
        let Some(table) = self.table.as_ref() else {
            return (false, String::new(), empty_card_slot(), empty_card_slot());
        };
        let Some(viewer) = self.viewer_seat else {
            return (false, String::new(), empty_card_slot(), empty_card_slot());
        };
        let view = table.player_view(viewer);
        if view.hole_cards.len() < 2 {
            return (false, String::new(), empty_card_slot(), empty_card_slot());
        }
        let owner = table.seats()[viewer].name.clone();
        let left = card_to_slint(view.hole_cards[0], false, true);
        let right = card_to_slint(view.hole_cards[1], false, true);
        (true, owner, left, right)
    }

    fn is_human_seat(&self, seat: usize) -> bool {
        self.bots.get(seat).is_some_and(Option::is_none)
            && self.llm_seats.get(seat).is_some_and(Option::is_none)
    }

    fn refresh_viewer_seat(&mut self) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if let TablePhase::AwaitingAction(seat) = table.phase()
            && self.is_human_seat(seat)
        {
            self.viewer_seat = Some(seat);
            return;
        }
        let current_valid = self
            .viewer_seat
            .is_some_and(|s| self.is_human_seat(s) && table.seats()[s].stack > 0);
        if !current_valid {
            self.viewer_seat = (0..self.bots.len())
                .find(|&i| self.is_human_seat(i) && table.seats()[i].stack > 0)
                .or_else(|| (0..self.bots.len()).find(|&i| self.is_human_seat(i)));
        }
    }

    fn sync_roster(&self, roster: &mut SeatRoster) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        let view = table.player_view(self.viewer_seat.unwrap_or(0));
        let acting = view.acting_seat;
        let descriptors = self.pot_descriptors();
        let eligible_highlight = self
            .resolution
            .highlighted_eligible_seats(self.selected_pot, &descriptors);
        let revealed_winners = self.resolution.revealed_winner_seats();
        let showdown_seats = self.resolution.showdown_seat_ids();
        let in_payout_phase = self.resolution.is_in_payout_phase();
        let show_all_outcomes =
            !self.resolution.has_resolution() || self.resolution.is_finished();

        for (i, ui_seat) in roster.seats_mut().iter_mut().enumerate() {
            let Some(ps) = view.seats.get(i) else {
                continue;
            };
            let dealing_busy = self.deal_intro.is_active() || self.board_reveal.is_active();
            ui_seat.chips = ps.stack as i32;
            ui_seat.is_dealer = view.dealer == i;
            ui_seat.is_active = !dealing_busy && acting == Some(i);
            ui_seat.is_thinking = !dealing_busy && acting == Some(i) && ui_seat.role.is_bot();
            ui_seat.has_cards = self.deal_intro.hands_picked_up()
                && matches!(ps.status, SeatStatus::Active | SeatStatus::AllIn)
                && (self.board_reveal.is_active() || !showdown_seats.contains(&i));
            ui_seat.is_pot_eligible = eligible_highlight.contains(&i);

            let outcome = self.seat_net_outcomes.get(i).and_then(|o| o.as_ref());
            let reveal_this_outcome = outcome.is_some_and(|net| {
                show_all_outcomes
                    || revealed_winners.contains(&i)
                    || (in_payout_phase && net.gross_awarded == 0 && net.net_profit < 0)
            });

            if let (true, Some(net)) = (reveal_this_outcome, outcome) {
                ui_seat.is_winner = net.gross_awarded > 0 && net.net_profit >= 0;
                ui_seat.net_delta_label = net.delta_pill.clone();
                ui_seat.net_delta_positive = net.is_positive;
            } else {
                ui_seat.is_winner = false;
                ui_seat.net_delta_label.clear();
                ui_seat.net_delta_positive = true;
            }

            ui_seat.status = if ps.status == SeatStatus::Eliminated {
                match ps.finish_place {
                    Some(place) => format!("Out (#{place})"),
                    None => "Eliminated".to_string(),
                }
            } else if ui_seat.is_thinking {
                "Thinking...".to_string()
            } else if ui_seat.is_active {
                "Your Turn".to_string()
            } else if let (true, Some(net)) = (reveal_this_outcome, outcome) {
                net.status_label.clone()
            } else {
                self.seat_statuses.get(i).cloned().unwrap_or_default()
            };
        }
    }

    fn seat_name(&self, seat: usize) -> String {
        self.table
            .as_ref()
            .and_then(|t| t.seats().get(seat))
            .map(|s| s.name.clone())
            .unwrap_or_else(|| format!("Seat {}", seat + 1))
    }

    fn push_log(&mut self, line: String) {
        self.hand_log.push(line);
        if self.hand_log.len() > MAX_HAND_LOG_ENTRIES {
            let excess = self.hand_log.len() - MAX_HAND_LOG_ENTRIES;
            self.hand_log.drain(0..excess);
        }
        self.hand_log_version = self.hand_log_version.wrapping_add(1);
    }

    fn ingest_events(&mut self, events: &[GameEvent]) {
        let mut saw_pot_award = false;

        for event in events {
            match event {
                GameEvent::HandStarted {
                    hand_number,
                    dealer,
                    blinds,
                } => {
                    let dealer_name = self.seat_name(*dealer);
                    self.push_log(format!(
                        "— Hand #{hand_number} (Dealer: {dealer_name}, Blinds ${}/${}) —",
                        blinds.small_blind, blinds.big_blind
                    ));
                }
                GameEvent::BlindPosted {
                    seat, amount, kind, ..
                } => {
                    let label = match kind {
                        BlindKind::Ante => format!("Ante ${amount}"),
                        BlindKind::SmallBlind => {
                            self.sb_seat = Some(*seat);
                            format!("SB ${amount}")
                        }
                        BlindKind::BigBlind => {
                            self.bb_seat = Some(*seat);
                            format!("BB ${amount}")
                        }
                    };
                    if let Some(slot) = self.seat_statuses.get_mut(*seat) {
                        *slot = label.clone();
                    }
                    let name = self.seat_name(*seat);
                    self.push_log(format!("• {name} posts {label}"));
                }
                GameEvent::HoleCardsDealt { seat, .. } => {
                    self.dealt_seats.push(*seat);
                }
                GameEvent::ActionTaken {
                    seat,
                    action,
                    chips_committed,
                    is_all_in,
                } => {
                    let cue = if *is_all_in {
                        SoundCue::ActionAllIn
                    } else {
                        match action {
                            PlayerAction::Fold => SoundCue::CardFold,
                            PlayerAction::Check => SoundCue::ActionCheck,
                            PlayerAction::Call => SoundCue::ActionCall,
                            PlayerAction::Bet(_) | PlayerAction::Raise(_) => SoundCue::ActionRaise,
                        }
                    };
                    self.pending_sounds.push(cue);

                    let badge = if *is_all_in {
                        format!("All-In (${chips_committed})")
                    } else {
                        match action {
                            PlayerAction::Fold => "Fold".to_string(),
                            PlayerAction::Check => "Check".to_string(),
                            PlayerAction::Call => format!("Call ${chips_committed}"),
                            PlayerAction::Bet(a) => format!("Bet ${a}"),
                            PlayerAction::Raise(to) => format!("Raise ${to}"),
                        }
                    };
                    if let Some(slot) = self.seat_statuses.get_mut(*seat) {
                        *slot = badge.clone();
                    }
                    let name = self.seat_name(*seat);
                    self.push_log(format!("• {name}: {badge}"));
                }
                GameEvent::StreetDealt { street, cards } => {
                    let start_slot = match street {
                        Street::Flop => 0,
                        Street::Turn => 3,
                        Street::River => 4,
                        Street::Preflop => 0,
                    };
                    self.board_reveal.enqueue_street(start_slot, cards);

                    let formatted: Vec<String> =
                        cards.iter().copied().map(format_card_pretty).collect();
                    self.push_log(format!("• {street}: {}", formatted.join(" ")));
                }
                GameEvent::ShowdownRevealed {
                    seat,
                    hole_cards,
                    hand_rank,
                    best_five,
                } => {
                    let board = self
                        .table
                        .as_ref()
                        .map(|t| t.player_view(self.viewer_seat.unwrap_or(0)).board)
                        .unwrap_or_default();
                    self.hand_showdowns.push(ShowdownEntry::new(
                        *seat,
                        hole_cards.clone(),
                        *hand_rank,
                        *best_five,
                        &board,
                    ));

                    let cards_str: Vec<String> =
                        hole_cards.iter().copied().map(format_card_pretty).collect();
                    let name = self.seat_name(*seat);
                    self.push_log(format!(
                        "• {name} shows {} ({hand_rank})",
                        cards_str.join(" ")
                    ));
                }
                GameEvent::PotAwarded {
                    pot_index, awards, ..
                } => {
                    saw_pot_award = true;
                    self.hand_awards.push((*pot_index, awards.clone()));
                }
                GameEvent::PlayerEliminated { seat, finish_place } => {
                    let name = self.seat_name(*seat);
                    self.push_log(format!("✕ {name} eliminated (#{finish_place})"));
                }
                GameEvent::HandEnded { .. } => {}
                GameEvent::TournamentEnded { winner } => {
                    let name = self.seat_name(*winner);
                    self.push_log(format!("🏆 {name} wins the tournament!"));
                }
            }
        }

        if saw_pot_award {
            self.finalize_hand_payouts();
        }
    }

    fn finalize_hand_payouts(&mut self) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        let view = table.player_view(self.viewer_seat.unwrap_or(0));
        let committed_by_seat: Vec<u64> = view.seats.iter().map(|s| s.committed_this_hand).collect();

        self.seat_net_outcomes = compute_seat_net_outcomes(&self.hand_awards, &committed_by_seat);

        let descriptors = self.pot_descriptors();
        for desc in &descriptors {
            if desc.awards.is_empty() {
                continue;
            }
            if desc.kind == PotKind::Uncalled && desc.awards.len() == 1 {
                let (seat, amt) = desc.awards[0];
                let name = self.seat_name(seat);
                self.push_log(format!("↩ Uncalled ${amt} returned to {name}"));
            } else {
                self.push_log(format!(
                    "★ {} (${}): {}",
                    desc.label, desc.amount, desc.winner_summary
                ));
            }
        }

        let mut net_entries: Vec<String> = Vec::new();
        for (seat, outcome) in self.seat_net_outcomes.iter().enumerate() {
            if let Some(net) = outcome {
                let name = self.seat_name(seat);
                if net.net_profit > 0 {
                    net_entries.push(format!("{name} +${}", net.net_profit));
                } else if net.net_profit == 0 {
                    net_entries.push(format!("{name} $0 (even)"));
                } else {
                    net_entries.push(format!("{name} -${} net", -net.net_profit));
                }
            }
        }
        if !net_entries.is_empty() {
            self.push_log(format!("  Net: {}", net_entries.join(", ")));
        }

        let steps: Vec<PotDescriptor> = descriptors
            .into_iter()
            .filter(|d| !d.awards.is_empty())
            .collect();
        let pacing = self.options.borrow().payout_pacing;
        self.resolution
            .start(self.hand_showdowns.clone(), steps, pacing);
    }
}

/// Persistent Slint `VecModel`s owned by `ActiveTableController` so per-frame animation
/// updates mutate rows in-place via `set_row_data` without destroying/recreating widgets.
struct ActiveTableUiModels {
    pots: Rc<VecModel<PotData>>,
    flying_chips: Rc<VecModel<FlyingChipData>>,
    showdown_hands: Rc<VecModel<ShowdownHandData>>,
    table_markers: Rc<VecModel<TableMarkerData>>,
    dealing_cards: Rc<VecModel<DealingCardData>>,
    board_reveal_cards: Rc<VecModel<BoardRevealCardData>>,
    community_cards: Rc<VecModel<CardData>>,
    hand_log: Rc<VecModel<SharedString>>,
    synced_log_version: Cell<u64>,
    llm_thought_history: Rc<VecModel<LlmThoughtItem>>,
    synced_thought_version: Cell<u64>,
}

impl ActiveTableUiModels {
    fn new() -> Self {
        Self {
            pots: Rc::new(VecModel::default()),
            flying_chips: Rc::new(VecModel::default()),
            showdown_hands: Rc::new(VecModel::default()),
            table_markers: Rc::new(VecModel::default()),
            dealing_cards: Rc::new(VecModel::default()),
            board_reveal_cards: Rc::new(VecModel::default()),
            community_cards: Rc::new(VecModel::default()),
            hand_log: Rc::new(VecModel::default()),
            synced_log_version: Cell::new(u64::MAX),
            llm_thought_history: Rc::new(VecModel::default()),
            synced_thought_version: Cell::new(u64::MAX),
        }
    }

    fn bind_to_ui(&self, ui: &AppWindow) {
        ui.set_pots(ModelRc::from(self.pots.clone()));
        ui.set_flying_chips(ModelRc::from(self.flying_chips.clone()));
        ui.set_showdown_hands(ModelRc::from(self.showdown_hands.clone()));
        ui.set_table_markers(ModelRc::from(self.table_markers.clone()));
        ui.set_dealing_cards(ModelRc::from(self.dealing_cards.clone()));
        ui.set_board_reveal_cards(ModelRc::from(self.board_reveal_cards.clone()));
        ui.set_community_cards(ModelRc::from(self.community_cards.clone()));
        ui.set_hand_log(ModelRc::from(self.hand_log.clone()));
        ui.set_llm_thought_history(ModelRc::from(self.llm_thought_history.clone()));
    }
}

/// Updates a persistent `VecModel` in-place when row count matches (avoiding Slint
/// repeater tear-down/recreation), falling back to `set_vec` only when length changes.
fn sync_vec_model<T: Clone + 'static>(model: &VecModel<T>, items: Vec<T>) {
    if model.row_count() == items.len() {
        for (idx, item) in items.into_iter().enumerate() {
            model.set_row_data(idx, item);
        }
    } else {
        model.set_vec(items);
    }
}

/// Lightweight per-frame sync called at 60 FPS when no discrete state transition occurred.
/// Only mutates the actively interpolating model/properties in-place.
fn sync_animation_frame_to_ui(
    ui: &AppWindow,
    models: &ActiveTableUiModels,
    state: &ActiveTableState,
) {
    if state.is_deal_intro_active() {
        ui.set_deck_pose(state.deck_pose());
        ui.set_board_slots_opacity(state.board_slots_opacity());
        sync_vec_model(&models.dealing_cards, state.dealing_cards_vec());
        return;
    }

    if state.is_board_reveal_active() {
        sync_vec_model(&models.board_reveal_cards, state.board_reveal_cards_vec());
        return;
    }

    match state.active_frame_kind() {
        ActiveFrameKind::PresentCards => {
            sync_vec_model(&models.showdown_hands, state.showdown_hands_vec());
        }
        ActiveFrameKind::WinnerSpotlight => {
            let spotlight = state.winner_spotlight();
            ui.set_spotlight_pulse(spotlight.pulse);
        }
        ActiveFrameKind::AwardPot => {
            sync_vec_model(&models.flying_chips, state.flying_chips_vec());
        }
        ActiveFrameKind::Static => {}
    }
}

/// Pushes all engine-derived Active Table properties into Slint (called only on
/// discrete events, user/bot actions, and stage transitions).
fn sync_active_table_to_ui(
    ui: &AppWindow,
    models: &ActiveTableUiModels,
    roster: &SeatRoster,
    state: &ActiveTableState,
) {
    roster.sync_to_ui(ui);
    ui.set_table_headline(SharedString::from(state.headline()));
    ui.set_pot_amount(state.pot_amount());
    sync_vec_model(&models.pots, state.pots_vec());
    ui.set_selected_pot_index(state.selected_pot_index());

    let (banner_text, banner_kind) = state.payout_banner();
    ui.set_payout_banner(SharedString::from(banner_text));
    ui.set_payout_banner_kind(banner_kind);
    sync_vec_model(&models.flying_chips, state.flying_chips_vec());
    sync_vec_model(&models.showdown_hands, state.showdown_hands_vec());
    sync_vec_model(&models.table_markers, state.table_markers_vec());
    ui.set_deck_pose(state.deck_pose());
    ui.set_board_slots_opacity(state.board_slots_opacity());
    sync_vec_model(&models.dealing_cards, state.dealing_cards_vec());
    sync_vec_model(&models.board_reveal_cards, state.board_reveal_cards_vec());
    ui.set_deal_intro_active(state.is_deal_intro_active());

    let stage_banner = state.stage_banner();
    ui.set_stage_title(SharedString::from(stage_banner.title));
    ui.set_stage_prompt(SharedString::from(stage_banner.prompt));
    ui.set_stage_clickable(stage_banner.clickable);
    ui.set_stage_waiting_for_click(stage_banner.waiting_for_click);

    let spotlight = state.winner_spotlight();
    ui.set_spotlight_visible(spotlight.visible);
    ui.set_spotlight_title(SharedString::from(spotlight.title));
    ui.set_spotlight_hand_label(SharedString::from(spotlight.hand_label));
    ui.set_spotlight_rarity_tier(spotlight.rarity_tier);
    ui.set_spotlight_pulse(spotlight.pulse);

    sync_vec_model(&models.community_cards, state.community_cards_vec());
    let log_ver = state.hand_log_version();
    if models.synced_log_version.get() != log_ver {
        models.hand_log.set_vec(state.hand_log_vec());
        models.synced_log_version.set(log_ver);
    }

    let (show_dock, owner, left, right) = state.hole_dock();
    ui.set_show_hole_dock(show_dock);
    ui.set_hole_dock_owner(SharedString::from(owner));
    ui.set_hole_left(left);
    ui.set_hole_right(right);

    let thinking = state.llm_thinking();
    ui.set_llm_thinking_visible(thinking.visible);
    ui.set_llm_thinking_speaker(SharedString::from(thinking.speaker.as_str()));
    ui.set_llm_thinking_model(SharedString::from(thinking.model.as_str()));
    ui.set_llm_thinking_action(SharedString::from(thinking.action_label.as_str()));
    ui.set_llm_thinking_text(SharedString::from(thinking.final_thought.as_str()));
    ui.set_llm_thinking_reasoning(SharedString::from(thinking.reasoning.as_str()));
    ui.set_llm_thinking_streaming(thinking.streaming);
    if models.synced_thought_version.get() != thinking.history_version {
        models.llm_thought_history.set_vec(state.llm_thought_history_vec());
        models.synced_thought_version.set(thinking.history_version);
    }

    match state.phase() {
        Some(TablePhase::BetweenHands) => {
            ui.set_can_next_hand(true);
            ui.set_next_hand_label(SharedString::from("Next Hand"));
        }
        Some(TablePhase::Finished { .. }) => {
            ui.set_can_next_hand(true);
            ui.set_next_hand_label(SharedString::from("New Tournament"));
        }
        _ => {
            ui.set_can_next_hand(false);
        }
    }

    if let Some(legal) = state.active_human_legal_actions() {
        ui.set_actions_enabled(true);
        ui.set_can_fold(legal.can_fold);
        ui.set_can_check(legal.can_check);
        ui.set_call_amount(legal.call_amount.unwrap_or(0) as i32);

        if let Some(r) = legal.bet_range {
            ui.set_can_bet_or_raise(true);
            ui.set_raise_button_prefix(SharedString::from("Bet"));
            ui.set_min_raise(r.min as f32);
            ui.set_max_raise(r.max as f32);
            ui.set_raise_amount(r.min as f32);
        } else if let Some(r) = legal.raise_range {
            ui.set_can_bet_or_raise(true);
            ui.set_raise_button_prefix(SharedString::from("Raise"));
            ui.set_min_raise(r.min as f32);
            ui.set_max_raise(r.max as f32);
            ui.set_raise_amount(r.min as f32);
        } else {
            ui.set_can_bet_or_raise(false);
            ui.set_raise_button_prefix(SharedString::from("Raise"));
        }
    } else {
        ui.set_actions_enabled(false);
        ui.set_can_fold(false);
        ui.set_can_check(false);
        ui.set_call_amount(0);
        ui.set_can_bet_or_raise(false);
    }
}

/// Starts (or stops) the 60fps table animation timer (deal intro + showdown/payout).
fn start_animation_timer_if_needed(
    animation_timer: &Rc<Timer>,
    bot_timer: &Rc<Timer>,
    ui_weak: &slint::Weak<AppWindow>,
    models: &Rc<ActiveTableUiModels>,
    roster: &Rc<RefCell<SeatRoster>>,
    state: &Rc<RefCell<ActiveTableState>>,
    sound: &Rc<SoundEngine>,
) {
    if !state.borrow().is_animating() {
        animation_timer.stop();
        return;
    }

    let last_tick = Rc::new(RefCell::new(Instant::now()));
    let timer_clone = animation_timer.clone();
    let bot_timer_clone = bot_timer.clone();
    let ui_weak = ui_weak.clone();
    let models = models.clone();
    let roster = roster.clone();
    let state = state.clone();
    let sound = sound.clone();

    animation_timer.start(
        TimerMode::Repeated,
        Duration::from_millis(RESOLUTION_FRAME_INTERVAL_MS),
        move || {
            let dt = {
                let mut prev = last_tick.borrow_mut();
                let now = Instant::now();
                let dt = now.duration_since(*prev).as_secs_f32().min(0.1);
                *prev = now;
                dt
            };
            let (still_running, discrete_changed, cues) = {
                let mut roster_mut = roster.borrow_mut();
                let mut state_mut = state.borrow_mut();
                let (running, changed) = state_mut.tick_animations(dt, &mut roster_mut);
                let cues = state_mut.drain_sounds();
                (running, changed, cues)
            };
            sound.play_all(cues);
            if let Some(ui) = ui_weak.upgrade() {
                if discrete_changed {
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                } else {
                    sync_animation_frame_to_ui(&ui, &models, &state.borrow());
                }
            } else {
                timer_clone.stop();
                return;
            }
            if !still_running {
                timer_clone.stop();
                schedule_bot_timer_if_needed(
                    &bot_timer_clone,
                    &timer_clone,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            }
        },
    );
}

enum LlmWorkerMsg {
    Stream {
        generation: u64,
        update: LlmStreamUpdate,
    },
    Done {
        generation: u64,
        seat: usize,
        decision: LlmDecision,
    },
}

const LLM_POLL_INTERVAL_MS: u64 = 60;

fn sync_api_key_status_to_ui(ui: &AppWindow, options: &GameOptions) {
    let (_, status) = resolve_api_key(&options.env_config);
    ui.set_env_file_path(SharedString::from(options.env_config.env_file_path.as_str()));
    ui.set_api_key_name(SharedString::from(options.env_config.key_name.as_str()));
    ui.set_api_key_status(SharedString::from(status.label()));
    ui.set_api_key_ok(status.is_available());
}

/// Schedules (or stops) the single-shot sync bot timer OR spawns an asynchronous OpenRouter LLM
/// worker thread with live streaming thought updates.
fn schedule_bot_timer_if_needed(
    bot_timer: &Rc<Timer>,
    animation_timer: &Rc<Timer>,
    ui_weak: &slint::Weak<AppWindow>,
    models: &Rc<ActiveTableUiModels>,
    roster: &Rc<RefCell<SeatRoster>>,
    state: &Rc<RefCell<ActiveTableState>>,
    sound: &Rc<SoundEngine>,
) {
    // Pause upcoming bot turns while the user is reading in the expanded Thought Inspector.
    if state.borrow().is_llm_inspector_open() {
        bot_timer.stop();
        return;
    }

    // 1. Check if an OpenRouter LLM seat is up to act.
    if state.borrow().is_llm_turn() {
        let maybe_req = {
            let mut roster_mut = roster.borrow_mut();
            let mut state_mut = state.borrow_mut();
            state_mut.begin_llm_turn(&mut roster_mut)
        };
        let Some((generation, seat, view, req, seed)) = maybe_req else {
            return;
        };
        if let Some(ui) = ui_weak.upgrade() {
            sync_active_table_to_ui(&ui, models, &roster.borrow(), &state.borrow());
        }

        let (tx, rx) = mpsc::channel::<LlmWorkerMsg>();
        std::thread::spawn(move || {
            let mut rng = StdRng::seed_from_u64(seed);
            let tx_stream = tx.clone();
            let decision = decide_with_openrouter(&view, &req, &mut rng, move |update| {
                let _ = tx_stream.send(LlmWorkerMsg::Stream { generation, update });
            });
            let _ = tx.send(LlmWorkerMsg::Done {
                generation,
                seat,
                decision,
            });
        });

        let bot_timer_clone = bot_timer.clone();
        let animation_timer_clone = animation_timer.clone();
        let ui_weak = ui_weak.clone();
        let models = models.clone();
        let roster = roster.clone();
        let state = state.clone();
        let sound = sound.clone();

        bot_timer.start(
            TimerMode::Repeated,
            Duration::from_millis(LLM_POLL_INTERVAL_MS),
            move || {
                let mut completed: Option<(u64, usize, LlmDecision)> = None;
                let mut stream_updated = false;
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        LlmWorkerMsg::Stream { generation, update } => {
                            if state.borrow_mut().update_llm_stream(generation, update) {
                                stream_updated = true;
                            }
                        }
                        LlmWorkerMsg::Done {
                            generation,
                            seat,
                            decision,
                        } => {
                            completed = Some((generation, seat, decision));
                            break;
                        }
                    }
                }

                if let Some((gen_id, seat_idx, decision)) = completed {
                    bot_timer_clone.stop();
                    let (applied, cues) = {
                        let mut roster_mut = roster.borrow_mut();
                        let mut state_mut = state.borrow_mut();
                        let applied =
                            state_mut.finish_llm_turn(gen_id, seat_idx, decision, &mut roster_mut);
                        let cues = state_mut.drain_sounds();
                        (applied, cues)
                    };
                    sound.play_all(cues);
                    if applied && let Some(ui) = ui_weak.upgrade() {
                        sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                    }
                    start_animation_timer_if_needed(
                        &animation_timer_clone,
                        &bot_timer_clone,
                        &ui_weak,
                        &models,
                        &roster,
                        &state,
                        &sound,
                    );
                    schedule_bot_timer_if_needed(
                        &bot_timer_clone,
                        &animation_timer_clone,
                        &ui_weak,
                        &models,
                        &roster,
                        &state,
                        &sound,
                    );
                    return;
                }

                if stream_updated && let Some(ui) = ui_weak.upgrade() {
                    let s = state.borrow();
                    let thinking = s.llm_thinking();
                    ui.set_llm_thinking_text(SharedString::from(thinking.final_thought.as_str()));
                    ui.set_llm_thinking_reasoning(SharedString::from(thinking.reasoning.as_str()));
                }
            },
        );
        return;
    }

    // 2. Otherwise handle synchronous built-in bots with randomized thinking delay.
    if !state.borrow().is_bots_turn() {
        bot_timer.stop();
        return;
    }

    let bot_timer_clone = bot_timer.clone();
    let animation_timer_clone = animation_timer.clone();
    let ui_weak = ui_weak.clone();
    let models = models.clone();
    let roster = roster.clone();
    let state = state.clone();
    let sound = sound.clone();

    let delay = state.borrow_mut().sample_bot_delay();
    bot_timer.start(
        TimerMode::SingleShot,
        delay,
        move || {
            let (stepped, cues) = {
                let mut roster_mut = roster.borrow_mut();
                let mut state_mut = state.borrow_mut();
                let stepped = state_mut.step_one_bot(&mut roster_mut);
                let cues = state_mut.drain_sounds();
                (stepped, cues)
            };
            sound.play_all(cues);
            if stepped && let Some(ui) = ui_weak.upgrade() {
                sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
            }
            start_animation_timer_if_needed(
                &animation_timer_clone,
                &bot_timer_clone,
                &ui_weak,
                &models,
                &roster,
                &state,
                &sound,
            );
            schedule_bot_timer_if_needed(
                &bot_timer_clone,
                &animation_timer_clone,
                &ui_weak,
                &models,
                &roster,
                &state,
                &sound,
            );
        },
    );
}

/// Coordinates interactions on the Active Table screen (`ui/active_table.slint`).
pub struct ActiveTableController {
    roster: Rc<RefCell<SeatRoster>>,
    options: Rc<RefCell<GameOptions>>,
    state: Rc<RefCell<ActiveTableState>>,
    ui_models: Rc<ActiveTableUiModels>,
    sound: Rc<SoundEngine>,
    bot_timer: Rc<Timer>,
    resolution_timer: Rc<Timer>,
}

impl ActiveTableController {
    pub fn new(
        roster: Rc<RefCell<SeatRoster>>,
        options: Rc<RefCell<GameOptions>>,
        sound: Rc<SoundEngine>,
    ) -> Self {
        Self {
            roster,
            state: Rc::new(RefCell::new(ActiveTableState::new(options.clone()))),
            options,
            ui_models: Rc::new(ActiveTableUiModels::new()),
            sound,
            bot_timer: Rc::new(Timer::default()),
            resolution_timer: Rc::new(Timer::default()),
        }
    }

    pub fn bind(self, ui: &AppWindow) {
        self.ui_models.bind_to_ui(ui);
        {
            let opts = self.options.borrow();
            ui.set_payout_pacing(opts.payout_pacing.as_i32());
            ui.set_shuffle_style(opts.shuffle_style.as_i32());
            ui.set_sound_volume(opts.sound_volume.as_i32());
            ui.set_ui_scale(opts.ui_scale.as_i32());
            ui.set_show_llm_thoughts(opts.show_llm_thoughts);
            sync_api_key_status_to_ui(ui, &opts);
        }
        sync_active_table_to_ui(
            ui,
            &self.ui_models,
            &self.roster.borrow(),
            &self.state.borrow(),
        );

        // Options: Payout Pacing (updates live even during an active showdown/payout)
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let options = self.options.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_set_payout_pacing(move |mode| {
                let pacing = PayoutPacing::from_i32(mode);
                options.borrow_mut().payout_pacing = pacing;
                let cues = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.apply_pacing_change(pacing, &mut roster_mut);
                    state_mut.drain_sounds()
                };
                sound.play_all(cues);
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_payout_pacing(pacing.as_i32());
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }

        // Options: Shuffle Style
        {
            let ui_weak = ui.as_weak();
            let options = self.options.clone();
            ui.on_set_shuffle_style(move |mode| {
                let style = ShuffleStyle::from_i32(mode);
                options.borrow_mut().shuffle_style = style;
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_shuffle_style(style.as_i32());
                }
            });
        }

        // Options: Sound Effects Volume Slider (0..=100)
        {
            let ui_weak = ui.as_weak();
            let options = self.options.clone();
            let sound = self.sound.clone();
            ui.on_set_sound_volume(move |percent| {
                let vol = SoundVolume::from_i32(percent);
                options.borrow_mut().sound_volume = vol;
                sound.set_muted(vol.is_muted());
                sound.set_volume(vol.volume());
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_sound_volume(vol.as_i32());
                }
            });
        }

        // Options: Proportional UI Scale Slider (80%..=130%)
        {
            let ui_weak = ui.as_weak();
            let options = self.options.clone();
            let base_scale = Rc::new(Cell::new(0.0f32));
            ui.on_set_ui_scale(move |percent| {
                let scale = UiScale::from_i32(percent);
                options.borrow_mut().ui_scale = scale;
                if let Some(ui) = ui_weak.upgrade() {
                    if base_scale.get() <= 0.0 {
                        let detected = ui.window().scale_factor();
                        base_scale.set(if detected > 0.1 { detected } else { 1.0 });
                    }
                    ui.set_ui_scale(scale.as_i32());
                    ui.window()
                        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                            scale_factor: base_scale.get() * scale.factor(),
                        });
                }
            });
        }

        // Options: Toggle Show LLM Thoughts (updates live mid-game!)
        {
            let ui_weak = ui.as_weak();
            let options = self.options.clone();
            ui.on_set_show_llm_thoughts(move |show| {
                options.borrow_mut().show_llm_thoughts = show;
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_show_llm_thoughts(show);
                }
            });
        }

        // Options: Save & Reload local .env file path and API key variable name
        {
            let ui_weak = ui.as_weak();
            let options = self.options.clone();
            ui.on_save_api_key_config(move |env_path, key_name| {
                {
                    let mut opts = options.borrow_mut();
                    let p = env_path.trim();
                    let k = key_name.trim();
                    opts.env_config.env_file_path = if p.is_empty() {
                        poker_bots::DEFAULT_ENV_FILE_PATH.to_string()
                    } else {
                        p.to_string()
                    };
                    opts.env_config.key_name = if k.is_empty() {
                        poker_bots::DEFAULT_API_KEY_NAME.to_string()
                    } else {
                        k.to_string()
                    };
                }
                if let Some(ui) = ui_weak.upgrade() {
                    sync_api_key_status_to_ui(&ui, &options.borrow());
                }
            });
        }

        // Local player flipped/hid their hole cards in the bottom dock
        {
            let sound = self.sound.clone();
            ui.on_hole_cards_flipped(move || {
                sound.play(SoundCue::CardFlip);
            });
        }

        // Expanded LLM Thought Inspector open/close (pauses bot turns while reading, resumes on close)
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_set_llm_inspector_open(move |open| {
                state.borrow_mut().set_llm_inspector_open(open);
                if open {
                    // Only stop the sync timer if no LLM network call is actively in flight.
                    if state.borrow().llm_in_flight_gen.is_none() {
                        bot_timer.stop();
                    }
                } else {
                    schedule_bot_timer_if_needed(
                        &bot_timer,
                        &resolution_timer,
                        &ui_weak,
                        &models,
                        &roster,
                        &state,
                        &sound,
                    );
                }
            });
        }

        // Start Table: initializes a live poker-engine Table from the configured SeatRoster
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_start_table(move || {
                bot_timer.stop();
                resolution_timer.stop();
                let cues = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.start_new_session(&mut roster_mut);
                    state_mut.drain_sounds()
                };
                sound.play_all(cues);
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_hole_revealed(false);
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
                schedule_bot_timer_if_needed(
                    &bot_timer,
                    &resolution_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }

        // Next Hand / New Tournament
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_next_hand(move || {
                bot_timer.stop();
                resolution_timer.stop();
                let cues = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.start_next_hand(&mut roster_mut);
                    state_mut.drain_sounds()
                };
                sound.play_all(cues);
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_hole_revealed(false);
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
                schedule_bot_timer_if_needed(
                    &bot_timer,
                    &resolution_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }

        // Click anywhere during round-start deal intro to speed up (or finish on 2nd click)
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_speed_up_deal(move || {
                let (handled, cues) = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    let handled = state_mut.speed_up_deal_on_click(&mut roster_mut);
                    let cues = state_mut.drain_sounds();
                    (handled, cues)
                };
                sound.play_all(cues);
                if handled && let Some(ui) = ui_weak.upgrade() {
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
                schedule_bot_timer_if_needed(
                    &bot_timer,
                    &resolution_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }

        // Click anywhere on table to advance or skip one showdown/payout stage
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_advance_stage(move || {
                let (advanced, cues) = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    let advanced = state_mut.advance_resolution_on_click(&mut roster_mut);
                    let cues = state_mut.drain_sounds();
                    (advanced, cues)
                };
                sound.play_all(cues);
                if advanced && let Some(ui) = ui_weak.upgrade() {
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }

        // Select / inspect a pot pill
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            ui.on_select_pot(move |idx| {
                if idx < 0 {
                    return;
                }
                {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.toggle_select_pot(idx as usize, &mut roster_mut);
                }
                if let Some(ui) = ui_weak.upgrade() {
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
            });
        }

        // Fold
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_action_fold(move || {
                let (viewer_changed, cues) = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    let changed =
                        state_mut.submit_human_action(PlayerAction::Fold, &mut roster_mut);
                    let cues = state_mut.drain_sounds();
                    (changed, cues)
                };
                sound.play_all(cues);
                if let Some(ui) = ui_weak.upgrade() {
                    if viewer_changed {
                        ui.set_hole_revealed(false);
                    }
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
                schedule_bot_timer_if_needed(
                    &bot_timer,
                    &resolution_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }

        // Check / Call
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_action_check_or_call(move || {
                let (viewer_changed, cues) = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    let changed = state_mut.submit_check_or_call(&mut roster_mut);
                    let cues = state_mut.drain_sounds();
                    (changed, cues)
                };
                sound.play_all(cues);
                if let Some(ui) = ui_weak.upgrade() {
                    if viewer_changed {
                        ui.set_hole_revealed(false);
                    }
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
                schedule_bot_timer_if_needed(
                    &bot_timer,
                    &resolution_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }

        // Bet / Raise
        {
            let ui_weak = ui.as_weak();
            let models = self.ui_models.clone();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let sound = self.sound.clone();
            let bot_timer = self.bot_timer.clone();
            let resolution_timer = self.resolution_timer.clone();
            ui.on_action_bet_or_raise(move |amount| {
                let (viewer_changed, cues) = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    let changed =
                        state_mut.submit_bet_or_raise(amount.max(0) as u64, &mut roster_mut);
                    let cues = state_mut.drain_sounds();
                    (changed, cues)
                };
                sound.play_all(cues);
                if let Some(ui) = ui_weak.upgrade() {
                    if viewer_changed {
                        ui.set_hole_revealed(false);
                    }
                    sync_active_table_to_ui(&ui, &models, &roster.borrow(), &state.borrow());
                }
                start_animation_timer_if_needed(
                    &resolution_timer,
                    &bot_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
                schedule_bot_timer_if_needed(
                    &bot_timer,
                    &resolution_timer,
                    &ui_weak,
                    &models,
                    &roster,
                    &state,
                    &sound,
                );
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_opts() -> Rc<RefCell<GameOptions>> {
        Rc::new(RefCell::new(GameOptions::default()))
    }

    #[test]
    fn start_new_session_deals_hand_and_updates_roster_from_engine() {
        let mut roster = SeatRoster::default_two_player();
        let mut state = ActiveTableState::with_seed(42, default_opts());

        state.start_new_session(&mut roster);

        assert_eq!(state.phase(), Some(TablePhase::AwaitingAction(0)));
        assert_eq!(state.pot_amount(), 30);
        assert_eq!(state.pot_descriptors().len(), 1);
        assert_eq!(state.pot_descriptors()[0].label, "Main Pot");
        assert_eq!(roster.seats()[0].chips, 990);
        assert_eq!(roster.seats()[1].chips, 980);
        assert!(roster.seats()[0].is_dealer);
        // During the deal intro, hole dock & actions wait until cards are picked up.
        assert!(state.is_deal_intro_active());
        assert!(!state.hole_dock().0);
        assert!(state.active_human_legal_actions().is_none());

        // Speed up & finish the deal intro -> cards are picked up and human can act!
        state.speed_up_deal_on_click(&mut roster);
        state.speed_up_deal_on_click(&mut roster);
        assert!(!state.is_deal_intro_active());
        assert!(roster.seats()[0].is_active);
        assert!(roster.seats()[0].has_cards);
        assert!(!state.is_bots_turn());
        assert!(!state.hand_log.is_empty());

        let (show_dock, owner, left, right) = state.hole_dock();
        assert!(show_dock);
        assert_eq!(owner, "Player 1");
        assert!(left.dealt && right.dealt);
    }

    #[test]
    fn fold_win_reports_net_profit_instead_of_gross_pot() {
        let mut roster = SeatRoster::default_two_player();
        let mut state = ActiveTableState::with_seed(42, default_opts());

        state.start_new_session(&mut roster);
        state.speed_up_deal_on_click(&mut roster);
        state.speed_up_deal_on_click(&mut roster);
        state.submit_human_action(PlayerAction::Fold, &mut roster);

        assert_eq!(state.phase(), Some(TablePhase::BetweenHands));
        let winner_outcome = state.seat_net_outcomes()[1]
            .as_ref()
            .expect("BB should have a net outcome");
        assert_eq!(winner_outcome.gross_awarded, 30);
        assert_eq!(winner_outcome.committed, 20);
        assert_eq!(winner_outcome.net_profit, 10);
        assert_eq!(winner_outcome.status_label, "Won +$10");
        assert_eq!(winner_outcome.delta_pill, "+$10");

        // Advance past the click prompt (if StepByStep) and the pot award animation.
        // During WaitPayoutPrompt (winnings phase), the folding loser's -$10 badge is already shown!
        assert!(!roster.seats()[0].is_winner);
        assert_eq!(roster.seats()[0].net_delta_label, "-$10");
        assert!(!roster.seats()[0].net_delta_positive);

        state.advance_resolution_on_click(&mut roster);
        state.tick_animations(5.0, &mut roster);
        assert!(roster.seats()[1].is_winner);
        assert_eq!(roster.seats()[1].status, "Won +$10");
        assert_eq!(roster.seats()[1].net_delta_label, "+$10");
        assert_eq!(roster.seats()[0].status, "Lost -$10");
        assert_eq!(roster.seats()[0].net_delta_label, "-$10");
    }

    #[test]
    fn human_and_bot_can_play_a_complete_hand_to_resolution() {
        let mut roster = SeatRoster::default_two_player();
        let mut state = ActiveTableState::with_seed(7, default_opts());

        state.start_new_session(&mut roster);
        state.speed_up_deal_on_click(&mut roster);
        state.speed_up_deal_on_click(&mut roster);

        for _ in 0..50 {
            if state.is_board_reveal_active() {
                state.tick_animations(5.0, &mut roster);
            }
            match state.phase() {
                Some(TablePhase::BetweenHands) | Some(TablePhase::Finished { .. }) => break,
                Some(TablePhase::AwaitingAction(_)) => {
                    if state.is_bots_turn() {
                        assert!(state.step_one_bot(&mut roster));
                    } else {
                        state.submit_check_or_call(&mut roster);
                    }
                }
                None => panic!("expected active table"),
            }
        }

        assert!(matches!(
            state.phase(),
            Some(TablePhase::BetweenHands) | Some(TablePhase::Finished { .. })
        ));
        let total_chips: i32 = roster.seats().iter().map(|s| s.chips).sum();
        assert_eq!(total_chips, DEFAULT_STARTING_CHIPS * 2);
    }

    #[test]
    fn llm_thought_history_preserves_full_reasoning_and_inspector_pause_flag() {
        let mut state = ActiveTableState::with_seed(11, default_opts());
        assert!(!state.is_llm_inspector_open());
        state.set_llm_inspector_open(true);
        assert!(state.is_llm_inspector_open());

        for i in 0..(MAX_LLM_THOUGHT_HISTORY + 5) {
            state.llm_thinking.push_history(LlmThoughtEntry {
                header: format!("Hand #{i} • Flop"),
                speaker: "AI 2".to_string(),
                model: "openrouter/free".to_string(),
                action_label: "Call".to_string(),
                final_thought: format!("Summary {i}"),
                reasoning: format!("Full untruncated chain of thought #{i}"),
                is_fallback: false,
            });
        }
        assert_eq!(state.llm_thinking().history.len(), MAX_LLM_THOUGHT_HISTORY);
        assert_eq!(state.llm_thinking().history[0].final_thought, "Summary 34");
        assert!(
            state.llm_thinking().history[0]
                .reasoning
                .contains("Full untruncated chain of thought #34")
        );
    }
}
