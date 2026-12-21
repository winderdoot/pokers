use std::f32::consts::PI;

use slint::{ModelRc, SharedString, VecModel};

use crate::{AppWindow, SeatData};

pub const MIN_SEATS: usize = 2;
pub const MAX_SEATS: usize = 9;
pub const DEFAULT_STARTING_CHIPS: i32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatRole {
    Empty,
    Human,
    BotTight,
    BotAggro,
    BotRandom,
    BotLlm,
}

impl SeatRole {
    pub fn from_slint_str(role: &str) -> Self {
        match role {
            "human" => Self::Human,
            "bot-tight" => Self::BotTight,
            "bot-aggro" => Self::BotAggro,
            "bot-random" => Self::BotRandom,
            "bot-llm" => Self::BotLlm,
            _ => Self::Empty,
        }
    }

    pub fn as_slint_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Human => "human",
            Self::BotTight => "bot-tight",
            Self::BotAggro => "bot-aggro",
            Self::BotRandom => "bot-random",
            Self::BotLlm => "bot-llm",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "Unassigned",
            Self::Human => "Local Player",
            Self::BotTight => "Tight Bot",
            Self::BotAggro => "Aggressive Bot",
            Self::BotRandom => "Random Bot",
            Self::BotLlm => "LLM Bot",
        }
    }

    pub fn default_name(self, seat_num: usize) -> String {
        match self {
            Self::Empty => format!("Seat {seat_num}"),
            Self::Human => format!("Player {seat_num}"),
            Self::BotTight => format!("TightBot {seat_num}"),
            Self::BotAggro => format!("AggroBot {seat_num}"),
            Self::BotRandom => format!("RandBot {seat_num}"),
            Self::BotLlm => format!("LLM Bot {seat_num}"),
        }
    }

    pub fn is_bot(self) -> bool {
        !matches!(self, Self::Empty | Self::Human)
    }
}

#[derive(Debug, Clone)]
pub struct SeatState {
    pub id: i32,
    pub name: String,
    pub role: SeatRole,
    pub assigned: bool,
    pub chips: i32,
    pub is_dealer: bool,
    pub status: String,
    pub is_thinking: bool,
    pub is_active: bool,
    pub has_cards: bool,
}

/// Manages the configured seats shared between Table Setup and Active Table.
#[derive(Debug, Clone)]
pub struct SeatRoster {
    seats: Vec<SeatState>,
    next_id: i32,
}

impl SeatRoster {
    pub fn default_two_player() -> Self {
        Self {
            seats: vec![
                SeatState {
                    id: 1,
                    name: "Player 1".to_string(),
                    role: SeatRole::Human,
                    assigned: true,
                    chips: DEFAULT_STARTING_CHIPS,
                    is_dealer: true,
                    status: String::new(),
                    is_thinking: false,
                    is_active: true,
                    has_cards: true,
                },
                SeatState {
                    id: 2,
                    name: "TightBot 2".to_string(),
                    role: SeatRole::BotTight,
                    assigned: true,
                    chips: DEFAULT_STARTING_CHIPS,
                    is_dealer: false,
                    status: "Thinking...".to_string(),
                    is_thinking: true,
                    is_active: false,
                    has_cards: true,
                },
            ],
            next_id: 3,
        }
    }

    #[cfg(test)]
    pub fn seats(&self) -> &[SeatState] {
        &self.seats
    }

    pub fn seat(&self, index: usize) -> Option<&SeatState> {
        self.seats.get(index)
    }

    pub fn add_empty_seat(&mut self) -> bool {
        if self.seats.len() >= MAX_SEATS {
            return false;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.seats.push(SeatState {
            id,
            name: String::new(),
            role: SeatRole::Empty,
            assigned: false,
            chips: DEFAULT_STARTING_CHIPS,
            is_dealer: false,
            status: String::new(),
            is_thinking: false,
            is_active: false,
            has_cards: false,
        });
        true
    }

    pub fn remove_seat(&mut self, index: usize) -> bool {
        if self.seats.len() <= MIN_SEATS || index >= self.seats.len() {
            return false;
        }
        self.seats.remove(index);
        true
    }

    pub fn assign_seat(&mut self, index: usize, role: SeatRole, name: &str) -> Option<String> {
        let seat = self.seats.get_mut(index)?;
        let trimmed = name.trim();
        let final_name = if trimmed.is_empty() {
            role.default_name(index + 1)
        } else {
            trimmed.to_string()
        };
        seat.role = role;
        seat.name = final_name.clone();
        seat.assigned = role != SeatRole::Empty;
        Some(final_name)
    }

    /// Populates initial mock table state (stacks, dealer button, statuses) when entering Active Table.
    pub fn prepare_for_active_table(&mut self) {
        for (i, seat) in self.seats.iter_mut().enumerate() {
            seat.chips = DEFAULT_STARTING_CHIPS;
            seat.is_dealer = i == 0;
            seat.is_active = i == 0;
            seat.is_thinking = i == 1 && seat.role.is_bot();
            seat.has_cards = true;
            seat.status = if i == 0 {
                "Your Turn".to_string()
            } else if seat.is_thinking {
                "Thinking...".to_string()
            } else if i % 2 == 0 {
                "Call $40".to_string()
            } else {
                "Check".to_string()
            };
        }
    }

    /// Toggles whether seated players currently hold hidden hole cards.
    pub fn toggle_all_seat_cards(&mut self) -> bool {
        let next_state = !self.seats.iter().any(|s| s.has_cards);
        for seat in &mut self.seats {
            seat.has_cards = next_state;
        }
        next_state
    }

    pub fn unassigned_count(&self) -> usize {
        self.seats.iter().filter(|s| !s.assigned).count()
    }

    pub fn can_start(&self) -> bool {
        self.unassigned_count() == 0 && self.seats.len() >= MIN_SEATS
    }

    pub fn to_slint_model(&self) -> ModelRc<SeatData> {
        let count = self.seats.len();
        let items: Vec<SeatData> = self
            .seats
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (orbit_x, orbit_y) = seat_orbit(i, count);
                SeatData {
                    id: s.id,
                    name: SharedString::from(s.name.as_str()),
                    role: SharedString::from(s.role.as_slint_str()),
                    role_label: SharedString::from(s.role.label()),
                    assigned: s.assigned,
                    orbit_x,
                    orbit_y,
                    chips: s.chips,
                    is_dealer: s.is_dealer,
                    status: SharedString::from(s.status.as_str()),
                    is_thinking: s.is_thinking,
                    is_active: s.is_active,
                    has_cards: s.has_cards,
                }
            })
            .collect();
        ModelRc::new(VecModel::from(items))
    }

    pub fn sync_to_ui(&self, ui: &AppWindow) {
        ui.set_seats(self.to_slint_model());
        ui.set_unassigned_count(self.unassigned_count() as i32);
        ui.set_can_start(self.can_start());
    }
}

/// Computes unit-circle `(cos, sin)` coordinates around the oval table.
/// Seat 0 starts at the bottom-center (6 o'clock) and seats proceed clockwise.
pub fn seat_orbit(index: usize, count: usize) -> (f32, f32) {
    let angle = PI / 2.0 + (2.0 * PI * index as f32) / (count.max(1) as f32);
    (angle.cos(), angle.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_respects_seat_bounds() {
        let mut roster = SeatRoster::default_two_player();
        assert_eq!(roster.seats().len(), MIN_SEATS);
        assert!(roster.can_start());
        assert!(!roster.remove_seat(0));

        while roster.seats().len() < MAX_SEATS {
            assert!(roster.add_empty_seat());
        }
        assert!(!roster.add_empty_seat());
        assert_eq!(roster.seats().len(), MAX_SEATS);
        assert_eq!(roster.unassigned_count(), MAX_SEATS - MIN_SEATS);
        assert!(!roster.can_start());

        assert!(roster.remove_seat(MAX_SEATS - 1));
        assert_eq!(roster.seats().len(), MAX_SEATS - 1);
    }

    #[test]
    fn assign_seat_uses_default_name_when_blank() {
        let mut roster = SeatRoster::default_two_player();
        assert!(roster.add_empty_seat());

        let name = roster.assign_seat(2, SeatRole::BotLlm, "   ");
        assert_eq!(name.as_deref(), Some("LLM Bot 3"));
        assert!(roster.can_start());
        assert_eq!(roster.seat(2).unwrap().role, SeatRole::BotLlm);
    }

    #[test]
    fn toggle_all_seat_cards_flips_all_seats() {
        let mut roster = SeatRoster::default_two_player();
        assert!(roster.seats().iter().all(|s| s.has_cards));

        assert!(!roster.toggle_all_seat_cards());
        assert!(roster.seats().iter().all(|s| !s.has_cards));

        assert!(roster.toggle_all_seat_cards());
        assert!(roster.seats().iter().all(|s| s.has_cards));
    }

    #[test]
    fn seat_role_round_trips_with_slint_strings() {
        let roles = [
            SeatRole::Empty,
            SeatRole::Human,
            SeatRole::BotTight,
            SeatRole::BotAggro,
            SeatRole::BotRandom,
            SeatRole::BotLlm,
        ];
        for role in roles {
            assert_eq!(SeatRole::from_slint_str(role.as_slint_str()), role);
        }
    }
}
