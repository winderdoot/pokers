use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::models::card::make_card;
use crate::models::seat::SeatRoster;
use crate::{AppWindow, CardData};

type CardSpec = (&'static str, i32);

const SAMPLE_BOARD: [CardSpec; 5] = [
    ("K", 1),  // K♥
    ("Q", 2),  // Q♦
    ("10", 0), // 10♠
    ("7", 3),  // 7♣
    ("A", 0),  // A♠
];

const SAMPLE_HOLE_PAIRS: [(CardSpec, CardSpec); 4] = [
    (("A", 0), ("K", 1)),  // A♠ K♥
    (("Q", 2), ("Q", 3)),  // Q♦ Q♣
    (("J", 1), ("10", 1)), // J♥ 10♥
    (("9", 3), ("8", 2)),  // 9♣ 8♦
];

/// Pure UI state for the Active Table prototype sandbox (unit-testable without Slint).
pub struct ActiveTableState {
    dealt_count: usize,
    hole_index: usize,
    hand_log: Vec<SharedString>,
}

impl Default for ActiveTableState {
    fn default() -> Self {
        Self::new()
    }
}

impl ActiveTableState {
    pub fn new() -> Self {
        Self {
            // Start with flop visible for immediate animation play
            dealt_count: 3,
            hole_index: 0,
            hand_log: vec![
                SharedString::from("Hand #1 — Prototype Sandbox (no engine running yet)"),
                SharedString::from("• Blinds posted: $10 / $20"),
                SharedString::from("• Flop dealt: K♥ Q♦ 10♠"),
                SharedString::from(
                    "• Tip: Hover & click your bottom-middle hole cards to test animations!",
                ),
            ],
        }
    }

    pub fn deal_next_street(&mut self) {
        self.dealt_count = match self.dealt_count {
            0 => 3,
            3 => 4,
            4 => 5,
            _ => 0,
        };
    }

    pub fn reset_board(&mut self) {
        self.dealt_count = 0;
    }

    pub fn cycle_hole_cards(&mut self) {
        self.hole_index = (self.hole_index + 1) % SAMPLE_HOLE_PAIRS.len();
    }

    pub fn record_action(&mut self, action: &str) {
        self.hand_log
            .push(SharedString::from(format!("• Player clicked: {action}")));
    }

    pub fn community_cards(&self) -> ModelRc<CardData> {
        let cards: Vec<CardData> = SAMPLE_BOARD
            .iter()
            .enumerate()
            .map(|(i, (rank, suit_idx))| {
                let dealt = i < self.dealt_count;
                make_card(rank, *suit_idx, dealt, dealt)
            })
            .collect();
        ModelRc::new(VecModel::from(cards))
    }

    pub fn current_hole_cards(&self) -> (CardData, CardData) {
        let ((r1, s1), (r2, s2)) = SAMPLE_HOLE_PAIRS[self.hole_index % SAMPLE_HOLE_PAIRS.len()];
        (make_card(r1, s1, false, true), make_card(r2, s2, false, true))
    }

    pub fn hand_log_model(&self) -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(self.hand_log.clone()))
    }
}

/// Coordinates interactions on the Active Table screen (`ui/active_table.slint`).
pub struct ActiveTableController {
    roster: Rc<RefCell<SeatRoster>>,
    state: Rc<RefCell<ActiveTableState>>,
}

impl ActiveTableController {
    pub fn new(roster: Rc<RefCell<SeatRoster>>) -> Self {
        Self {
            roster,
            state: Rc::new(RefCell::new(ActiveTableState::new())),
        }
    }

    pub fn bind(self, ui: &AppWindow) {
        {
            let state = self.state.borrow();
            ui.set_community_cards(state.community_cards());
            let (h1, h2) = state.current_hole_cards();
            ui.set_hole_left(h1);
            ui.set_hole_right(h2);
            ui.set_hand_log(state.hand_log_model());
        }

        // Start Table (populate mock active-table badges)
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster.clone();
            ui.on_start_table(move || {
                let mut roster_mut = roster.borrow_mut();
                roster_mut.prepare_for_active_table();
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_hole_revealed(false);
                    roster_mut.sync_to_ui(&ui);
                }
            });
        }

        // Toggle Seat Hands (show/hide mini fanned hidden cards under portraits)
        {
            let ui_weak = ui.as_weak();
            let roster = self.roster;
            ui.on_toggle_seat_hands(move || {
                let mut roster_mut = roster.borrow_mut();
                roster_mut.toggle_all_seat_cards();
                if let Some(ui) = ui_weak.upgrade() {
                    roster_mut.sync_to_ui(&ui);
                }
            });
        }

        // Deal Next Street (0 -> 3 Flop -> 4 Turn -> 5 River -> 0)
        {
            let ui_weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_deal_next_street(move || {
                let mut state_mut = state.borrow_mut();
                state_mut.deal_next_street();
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_community_cards(state_mut.community_cards());
                }
            });
        }

        // Reset Board
        {
            let ui_weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_reset_board(move || {
                let mut state_mut = state.borrow_mut();
                state_mut.reset_board();
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_community_cards(state_mut.community_cards());
                }
            });
        }

        // Swap Hole Cards
        {
            let ui_weak = ui.as_weak();
            let state = self.state.clone();
            ui.on_cycle_hole_cards(move || {
                let mut state_mut = state.borrow_mut();
                state_mut.cycle_hole_cards();
                if let Some(ui) = ui_weak.upgrade() {
                    let (h1, h2) = state_mut.current_hole_cards();
                    ui.set_hole_left(h1);
                    ui.set_hole_right(h2);
                }
            });
        }

        // Mock Action (appends to hand log so buttons give visible feedback)
        {
            let ui_weak = ui.as_weak();
            let state = self.state;
            ui.on_mock_action(move |action| {
                let mut state_mut = state.borrow_mut();
                state_mut.record_action(action.as_str());
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_hand_log(state_mut.hand_log_model());
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deal_next_street_cycles_flop_turn_river_reset() {
        let mut state = ActiveTableState::new();
        assert_eq!(state.dealt_count, 3);
        state.deal_next_street();
        assert_eq!(state.dealt_count, 4);
        state.deal_next_street();
        assert_eq!(state.dealt_count, 5);
        state.deal_next_street();
        assert_eq!(state.dealt_count, 0);
        state.deal_next_street();
        assert_eq!(state.dealt_count, 3);
    }

    #[test]
    fn reset_board_and_cycle_hole_cards_update_state() {
        let mut state = ActiveTableState::new();
        state.reset_board();
        assert_eq!(state.dealt_count, 0);

        let (first_left, _) = state.current_hole_cards();
        state.cycle_hole_cards();
        let (second_left, _) = state.current_hole_cards();
        assert_ne!(first_left.rank, second_left.rank);
    }

    #[test]
    fn record_action_appends_to_hand_log() {
        let mut state = ActiveTableState::new();
        let initial_len = state.hand_log.len();
        state.record_action("Call");
        assert_eq!(state.hand_log.len(), initial_len + 1);
        assert_eq!(state.hand_log.last().unwrap().as_str(), "• Player clicked: Call");
    }
}
