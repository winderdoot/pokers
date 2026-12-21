pub mod payouts;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use poker_engine::{
    BlindKind, BlindLevel, BlindSchedule, Bot, CallingStationBot, ForcedBets, GameEvent,
    LegalActions, PlayerAction, RandomBot, SeatStatus, Table, TableConfig, TablePhase,
    TexasHoldem, TightAggressiveBot,
};
use rand::SeedableRng;
use rand::rngs::StdRng;
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::models::card::{card_to_slint, empty_card_slot, format_card_pretty};
use crate::models::seat::{DEFAULT_STARTING_CHIPS, SeatRole, SeatRoster};
use crate::screens::active_table::payouts::{
    PayoutAnimator, PotDescriptor, PotKind, SeatNetOutcome, compute_seat_net_outcomes,
    describe_pots, to_slint_pots,
};
use crate::{AppWindow, CardData, FlyingChipData, PotData};

const BOT_STEP_DELAY_MS: u64 = 400;
const PAYOUT_FRAME_INTERVAL_MS: u64 = 16;
const MAX_HAND_LOG_ENTRIES: usize = 200;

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
        SeatRole::Human | SeatRole::Empty => None,
        SeatRole::BotTight => Some(Box::new(TightAggressiveBot::new(name))),
        SeatRole::BotAggro => Some(Box::new(TightAggressiveBot::new(name))),
        SeatRole::BotRandom => Some(Box::new(RandomBot::new(name))),
        SeatRole::BotLlm => Some(Box::new(CallingStationBot::new(name))),
    }
}

/// Pure Rust controller state for the Active Table screen (unit-testable without Slint).
pub struct ActiveTableState {
    table: Option<Table<TexasHoldem>>,
    bots: Vec<Option<Box<dyn Bot>>>,
    rng: StdRng,
    hand_log: Vec<String>,
    seat_statuses: Vec<String>,
    viewer_seat: Option<usize>,
    hand_awards: Vec<(usize, Vec<(usize, u64)>)>,
    seat_net_outcomes: Vec<Option<SeatNetOutcome>>,
    selected_pot: Option<usize>,
    payout_animator: PayoutAnimator,
}

impl Default for ActiveTableState {
    fn default() -> Self {
        Self::new()
    }
}

impl ActiveTableState {
    pub fn new() -> Self {
        Self {
            table: None,
            bots: Vec::new(),
            rng: StdRng::from_os_rng(),
            hand_log: Vec::new(),
            seat_statuses: Vec::new(),
            viewer_seat: None,
            hand_awards: Vec::new(),
            seat_net_outcomes: Vec::new(),
            selected_pot: None,
            payout_animator: PayoutAnimator::default(),
        }
    }

    #[cfg(test)]
    pub fn with_seed(seed: u64) -> Self {
        Self {
            table: None,
            bots: Vec::new(),
            rng: StdRng::seed_from_u64(seed),
            hand_log: Vec::new(),
            seat_statuses: Vec::new(),
            viewer_seat: None,
            hand_awards: Vec::new(),
            seat_net_outcomes: Vec::new(),
            selected_pot: None,
            payout_animator: PayoutAnimator::default(),
        }
    }

    /// Starts a fresh Sit-and-Go tournament using the configured `roster`, and deals Hand #1.
    pub fn start_new_session(&mut self, roster: &mut SeatRoster) {
        let player_names: Vec<String> = roster.seats().iter().map(|s| s.name.clone()).collect();
        let bots: Vec<Option<Box<dyn Bot>>> = roster
            .seats()
            .iter()
            .map(|s| build_bot_for_role(s.role, &s.name))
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
        self.viewer_seat = bots.iter().position(Option::is_none);
        self.bots = bots;
        self.table = Some(table);
        self.hand_log.clear();
        self.hand_awards.clear();
        self.selected_pot = None;
        self.payout_animator.clear();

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
        self.selected_pot = None;
        self.payout_animator.clear();

        if let Ok(events) = table.start_hand(&mut self.rng) {
            self.ingest_events(&events);
            self.refresh_viewer_seat();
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

    /// Returns `true` if a payout animation is currently running.
    pub fn is_payout_animating(&self) -> bool {
        self.payout_animator.is_running()
    }

    /// Advances the payout animation clock to `elapsed_secs`. Returns `true` while still playing.
    pub fn sample_payout_animation(&mut self, elapsed_secs: f32, roster: &mut SeatRoster) -> bool {
        let still_running = self.payout_animator.sample(elapsed_secs);
        self.sync_roster(roster);
        still_running
    }

    /// Returns `true` if the currently acting seat is controlled by a bot.
    pub fn is_bots_turn(&self) -> bool {
        let Some(TablePhase::AwaitingAction(seat)) = self.phase() else {
            return false;
        };
        self.bots.get(seat).is_some_and(Option::is_some)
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
        if self.bots.get(seat).is_some_and(Option::is_some) {
            return false;
        }
        let Some(table) = self.table.as_mut() else {
            return false;
        };

        if let Ok(events) = table.apply_action(seat, action) {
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
        let table = self.table.as_ref()?;
        let TablePhase::AwaitingAction(seat) = table.phase() else {
            return None;
        };
        if self.bots.get(seat).is_some_and(Option::is_some) {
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

    pub fn pots_model(&self) -> ModelRc<PotData> {
        let descriptors = self.pot_descriptors();
        let rows = to_slint_pots(&descriptors, &self.payout_animator, self.selected_pot);
        ModelRc::new(VecModel::from(rows))
    }

    pub fn flying_chips_model(&self) -> ModelRc<FlyingChipData> {
        let seat_count = self.table.as_ref().map_or(0, |t| t.seats().len());
        let chips = self.payout_animator.flying_chips(seat_count);
        ModelRc::new(VecModel::from(chips))
    }

    pub fn payout_banner(&self) -> (String, i32) {
        let names: Vec<String> = self
            .table
            .as_ref()
            .map(|t| t.seats().iter().map(|s| s.name.clone()).collect())
            .unwrap_or_default();
        self.payout_animator.banner(&names)
    }

    #[cfg(test)]
    pub fn seat_net_outcomes(&self) -> &[Option<SeatNetOutcome>] {
        &self.seat_net_outcomes
    }

    pub fn community_cards(&self) -> ModelRc<CardData> {
        let board = self
            .table
            .as_ref()
            .map(|t| t.player_view(self.viewer_seat.unwrap_or(0)).board)
            .unwrap_or_default();

        let mut cards = Vec::with_capacity(5);
        for i in 0..5 {
            if let Some(&card) = board.get(i) {
                cards.push(card_to_slint(card, true, true));
            } else {
                cards.push(empty_card_slot());
            }
        }
        ModelRc::new(VecModel::from(cards))
    }

    pub fn hole_dock(&self) -> (bool, String, CardData, CardData) {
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

    pub fn hand_log_model(&self) -> ModelRc<SharedString> {
        let items: Vec<SharedString> = self.hand_log.iter().map(SharedString::from).collect();
        ModelRc::new(VecModel::from(items))
    }

    fn refresh_viewer_seat(&mut self) {
        let Some(table) = self.table.as_ref() else {
            return;
        };
        // If it's a human's turn, focus the hole dock on that human (hot-seat support).
        if let TablePhase::AwaitingAction(seat) = table.phase()
            && self.bots.get(seat).is_some_and(Option::is_none)
        {
            self.viewer_seat = Some(seat);
            return;
        }
        // Otherwise keep the current human viewer if they still have chips, or pick the first active human.
        let current_valid = self.viewer_seat.is_some_and(|s| {
            self.bots.get(s).is_some_and(Option::is_none) && table.seats()[s].stack > 0
        });
        if !current_valid {
            self.viewer_seat = self
                .bots
                .iter()
                .enumerate()
                .find(|&(i, b)| b.is_none() && table.seats()[i].stack > 0)
                .map(|(i, _)| i)
                .or_else(|| self.bots.iter().position(Option::is_none));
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
            .payout_animator
            .highlighted_eligible_seats(self.selected_pot, &descriptors);
        let revealed_winners = self.payout_animator.revealed_winner_seats();
        let show_all_outcomes =
            !self.payout_animator.has_payouts() || self.payout_animator.is_finished();

        for (i, ui_seat) in roster.seats_mut().iter_mut().enumerate() {
            let Some(ps) = view.seats.get(i) else {
                continue;
            };
            ui_seat.chips = ps.stack as i32;
            ui_seat.is_dealer = view.dealer == i;
            ui_seat.is_active = acting == Some(i);
            ui_seat.is_thinking = acting == Some(i) && ui_seat.role.is_bot();
            ui_seat.has_cards = matches!(ps.status, SeatStatus::Active | SeatStatus::AllIn);
            ui_seat.is_pot_eligible = eligible_highlight.contains(&i);

            let outcome = self.seat_net_outcomes.get(i).and_then(|o| o.as_ref());
            let reveal_this_winner =
                outcome.is_some() && (show_all_outcomes || revealed_winners.contains(&i));

            if let (true, Some(net)) = (reveal_this_winner, outcome) {
                ui_seat.is_winner = net.net_profit >= 0;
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
            } else if let (true, Some(net)) = (reveal_this_winner, outcome) {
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
                        BlindKind::SmallBlind => format!("SB ${amount}"),
                        BlindKind::BigBlind => format!("BB ${amount}"),
                    };
                    if let Some(slot) = self.seat_statuses.get_mut(*seat) {
                        *slot = label.clone();
                    }
                    let name = self.seat_name(*seat);
                    self.push_log(format!("• {name} posts {label}"));
                }
                GameEvent::HoleCardsDealt { .. } => {}
                GameEvent::ActionTaken {
                    seat,
                    action,
                    chips_committed,
                    is_all_in,
                } => {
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
                    let formatted: Vec<String> =
                        cards.iter().copied().map(format_card_pretty).collect();
                    self.push_log(format!("• {street}: {}", formatted.join(" ")));
                }
                GameEvent::ShowdownRevealed {
                    seat,
                    hole_cards,
                    hand_rank,
                } => {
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

        // Log net profit summary per winning seat for clarity.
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
        self.payout_animator.start(steps);
    }
}

/// Pushes all engine-derived Active Table properties into Slint.
fn sync_active_table_to_ui(ui: &AppWindow, roster: &SeatRoster, state: &ActiveTableState) {
    roster.sync_to_ui(ui);
    ui.set_table_headline(SharedString::from(state.headline()));
    ui.set_pot_amount(state.pot_amount());
    ui.set_pots(state.pots_model());
    ui.set_selected_pot_index(state.selected_pot_index());
    let (banner_text, banner_kind) = state.payout_banner();
    ui.set_payout_banner(SharedString::from(banner_text));
    ui.set_payout_banner_kind(banner_kind);
    ui.set_flying_chips(state.flying_chips_model());
    ui.set_community_cards(state.community_cards());
    ui.set_hand_log(state.hand_log_model());

    let (show_dock, owner, left, right) = state.hole_dock();
    ui.set_show_hole_dock(show_dock);
    ui.set_hole_dock_owner(SharedString::from(owner));
    ui.set_hole_left(left);
    ui.set_hole_right(right);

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

/// Starts the 60fps payout animation timer if a hand just resolved with pot awards.
fn start_payout_animation_if_needed(
    payout_timer: &Rc<Timer>,
    ui_weak: &slint::Weak<AppWindow>,
    roster: &Rc<RefCell<SeatRoster>>,
    state: &Rc<RefCell<ActiveTableState>>,
) {
    if !state.borrow().is_payout_animating() {
        payout_timer.stop();
        return;
    }

    let started_at = Instant::now();
    let timer_clone = payout_timer.clone();
    let ui_weak = ui_weak.clone();
    let roster = roster.clone();
    let state = state.clone();

    payout_timer.start(
        TimerMode::Repeated,
        Duration::from_millis(PAYOUT_FRAME_INTERVAL_MS),
        move || {
            let elapsed = started_at.elapsed().as_secs_f32();
            let still_running = {
                let mut roster_mut = roster.borrow_mut();
                let mut state_mut = state.borrow_mut();
                state_mut.sample_payout_animation(elapsed, &mut roster_mut)
            };
            if let Some(ui) = ui_weak.upgrade() {
                sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
            } else {
                timer_clone.stop();
                return;
            }
            if !still_running {
                timer_clone.stop();
            }
        },
    );
}

/// Schedules (or stops) the single-shot bot turn timer based on whether a bot is up to act.
fn schedule_bot_timer_if_needed(
    bot_timer: &Rc<Timer>,
    payout_timer: &Rc<Timer>,
    ui_weak: &slint::Weak<AppWindow>,
    roster: &Rc<RefCell<SeatRoster>>,
    state: &Rc<RefCell<ActiveTableState>>,
) {
    if !state.borrow().is_bots_turn() {
        bot_timer.stop();
        return;
    }

    let bot_timer_clone = bot_timer.clone();
    let payout_timer_clone = payout_timer.clone();
    let ui_weak = ui_weak.clone();
    let roster = roster.clone();
    let state = state.clone();

    bot_timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(BOT_STEP_DELAY_MS),
        move || {
            let stepped = {
                let mut roster_mut = roster.borrow_mut();
                let mut state_mut = state.borrow_mut();
                state_mut.step_one_bot(&mut roster_mut)
            };
            if stepped && let Some(ui) = ui_weak.upgrade() {
                sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
            }
            start_payout_animation_if_needed(&payout_timer_clone, &ui_weak, &roster, &state);
            schedule_bot_timer_if_needed(
                &bot_timer_clone,
                &payout_timer_clone,
                &ui_weak,
                &roster,
                &state,
            );
        },
    );
}

/// Coordinates interactions on the Active Table screen (`ui/active_table.slint`).
pub struct ActiveTableController {
    roster: Rc<RefCell<SeatRoster>>,
    state: Rc<RefCell<ActiveTableState>>,
    bot_timer: Rc<Timer>,
    payout_timer: Rc<Timer>,
}

impl ActiveTableController {
    pub fn new(roster: Rc<RefCell<SeatRoster>>) -> Self {
        Self {
            roster,
            state: Rc::new(RefCell::new(ActiveTableState::new())),
            bot_timer: Rc::new(Timer::default()),
            payout_timer: Rc::new(Timer::default()),
        }
    }

    pub fn bind(self, ui: &AppWindow) {
        sync_active_table_to_ui(ui, &self.roster.borrow(), &self.state.borrow());

        // Start Table: initializes a live poker-engine Table from the configured SeatRoster
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let bot_timer = self.bot_timer.clone();
            let payout_timer = self.payout_timer.clone();
            ui.on_start_table(move || {
                bot_timer.stop();
                payout_timer.stop();
                {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.start_new_session(&mut roster_mut);
                }
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_hole_revealed(false);
                    sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
                }
                start_payout_animation_if_needed(&payout_timer, &ui_weak, &roster, &state);
                schedule_bot_timer_if_needed(&bot_timer, &payout_timer, &ui_weak, &roster, &state);
            });
        }

        // Next Hand / New Tournament
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let bot_timer = self.bot_timer.clone();
            let payout_timer = self.payout_timer.clone();
            ui.on_next_hand(move || {
                bot_timer.stop();
                payout_timer.stop();
                {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.start_next_hand(&mut roster_mut);
                }
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_hole_revealed(false);
                    sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
                }
                start_payout_animation_if_needed(&payout_timer, &ui_weak, &roster, &state);
                schedule_bot_timer_if_needed(&bot_timer, &payout_timer, &ui_weak, &roster, &state);
            });
        }

        // Select / inspect a pot pill
        {
            let ui_weak = ui.as_weak();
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
                    sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
                }
            });
        }

        // Fold
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let bot_timer = self.bot_timer.clone();
            let payout_timer = self.payout_timer.clone();
            ui.on_action_fold(move || {
                let viewer_changed = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.submit_human_action(PlayerAction::Fold, &mut roster_mut)
                };
                if let Some(ui) = ui_weak.upgrade() {
                    if viewer_changed {
                        ui.set_hole_revealed(false);
                    }
                    sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
                }
                start_payout_animation_if_needed(&payout_timer, &ui_weak, &roster, &state);
                schedule_bot_timer_if_needed(&bot_timer, &payout_timer, &ui_weak, &roster, &state);
            });
        }

        // Check / Call
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let bot_timer = self.bot_timer.clone();
            let payout_timer = self.payout_timer.clone();
            ui.on_action_check_or_call(move || {
                let viewer_changed = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.submit_check_or_call(&mut roster_mut)
                };
                if let Some(ui) = ui_weak.upgrade() {
                    if viewer_changed {
                        ui.set_hole_revealed(false);
                    }
                    sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
                }
                start_payout_animation_if_needed(&payout_timer, &ui_weak, &roster, &state);
                schedule_bot_timer_if_needed(&bot_timer, &payout_timer, &ui_weak, &roster, &state);
            });
        }

        // Bet / Raise
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            let state = self.state.clone();
            let bot_timer = self.bot_timer.clone();
            let payout_timer = self.payout_timer.clone();
            ui.on_action_bet_or_raise(move |amount| {
                let viewer_changed = {
                    let mut roster_mut = roster.borrow_mut();
                    let mut state_mut = state.borrow_mut();
                    state_mut.submit_bet_or_raise(amount.max(0) as u64, &mut roster_mut)
                };
                if let Some(ui) = ui_weak.upgrade() {
                    if viewer_changed {
                        ui.set_hole_revealed(false);
                    }
                    sync_active_table_to_ui(&ui, &roster.borrow(), &state.borrow());
                }
                start_payout_animation_if_needed(&payout_timer, &ui_weak, &roster, &state);
                schedule_bot_timer_if_needed(&bot_timer, &payout_timer, &ui_weak, &roster, &state);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_new_session_deals_hand_and_updates_roster_from_engine() {
        let mut roster = SeatRoster::default_two_player();
        let mut state = ActiveTableState::with_seed(42);

        state.start_new_session(&mut roster);

        // Hand #1 heads-up: seat 0 (Human) is dealer/SB ($10), seat 1 (Bot) is BB ($20).
        assert_eq!(state.phase(), Some(TablePhase::AwaitingAction(0)));
        assert_eq!(state.pot_amount(), 30);
        assert_eq!(state.pot_descriptors().len(), 1);
        assert_eq!(state.pot_descriptors()[0].label, "Main Pot");
        assert_eq!(roster.seats()[0].chips, 990);
        assert_eq!(roster.seats()[1].chips, 980);
        assert!(roster.seats()[0].is_dealer);
        assert!(roster.seats()[0].is_active);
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
        let mut state = ActiveTableState::with_seed(42);

        state.start_new_session(&mut roster);
        // Seat 0 (SB $10) folds -> Seat 1 (BB $20) wins pot of $30, net profit is +$10!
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

        // After payout animation finishes, roster reflects net profit badge and winner highlight.
        state.sample_payout_animation(5.0, &mut roster);
        assert!(roster.seats()[1].is_winner);
        assert_eq!(roster.seats()[1].status, "Won +$10");
        assert_eq!(roster.seats()[1].net_delta_label, "+$10");
    }

    #[test]
    fn human_and_bot_can_play_a_complete_hand_to_resolution() {
        let mut roster = SeatRoster::default_two_player();
        let mut state = ActiveTableState::with_seed(7);

        state.start_new_session(&mut roster);

        // Human calls/checks whenever it's their turn, bots step via step_one_bot.
        for _ in 0..50 {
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
}
