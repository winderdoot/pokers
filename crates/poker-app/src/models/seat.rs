use std::f32::consts::PI;

use poker_bots::{LlmPersona, OPENROUTER_FREE_ROUTER};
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
    BotManiac,
    BotStation,
    BotRandom,
    BotNit,
    BotTrapper,
    BotShark,
    BotShover,
    BotTilt,
    BotLlm,
}

impl SeatRole {
    pub fn from_slint_str(role: &str) -> Self {
        match role {
            "human" => Self::Human,
            "bot-tight" => Self::BotTight,
            "bot-aggro" | "bot-maniac" => Self::BotManiac,
            "bot-station" => Self::BotStation,
            "bot-random" => Self::BotRandom,
            "bot-nit" => Self::BotNit,
            "bot-trapper" => Self::BotTrapper,
            "bot-shark" => Self::BotShark,
            "bot-shover" => Self::BotShover,
            "bot-tilt" => Self::BotTilt,
            "bot-llm" => Self::BotLlm,
            _ => Self::Empty,
        }
    }

    pub fn as_slint_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Human => "human",
            Self::BotTight => "bot-tight",
            Self::BotManiac => "bot-aggro",
            Self::BotStation => "bot-station",
            Self::BotRandom => "bot-random",
            Self::BotNit => "bot-nit",
            Self::BotTrapper => "bot-trapper",
            Self::BotShark => "bot-shark",
            Self::BotShover => "bot-shover",
            Self::BotTilt => "bot-tilt",
            Self::BotLlm => "bot-llm",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "Unassigned",
            Self::Human => "Local Player",
            Self::BotTight => "Tight Bot",
            Self::BotManiac => "Maniac Bot",
            Self::BotStation => "Station Bot",
            Self::BotRandom => "Random Bot",
            Self::BotNit => "Nit Bot",
            Self::BotTrapper => "Trapper Bot",
            Self::BotShark => "Shark Bot",
            Self::BotShover => "Shover Bot",
            Self::BotTilt => "Tilt Bot",
            Self::BotLlm => "LLM Bot",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Empty => "Click to assign a player or bot",
            Self::Human => "Controlled locally at this keyboard",
            Self::BotTight => "Selective hands, strong value bets",
            Self::BotManiac => "Loose, relentless raises & bluffs",
            Self::BotStation => "Rarely folds, calls almost any bet",
            Self::BotRandom => "Unpredictable wildcard actions",
            Self::BotNit => "Ultra-tight; only plays premium hands",
            Self::BotTrapper => "Slow-plays monsters, springs check-raises",
            Self::BotShark => "Monte Carlo pot-odds & position pro",
            Self::BotShover => "Solid deep, all-in push/fold when short",
            Self::BotTilt => "Calm until a big loss triggers wild play",
            Self::BotLlm => "OpenRouter AI model with live thoughts",
        }
    }

    pub fn default_name(self, seat_num: usize) -> String {
        match self {
            Self::Empty => format!("Seat {seat_num}"),
            Self::Human => format!("Player {seat_num}"),
            Self::BotTight => format!("Tight {seat_num}"),
            Self::BotManiac => format!("Maniac {seat_num}"),
            Self::BotStation => format!("Station {seat_num}"),
            Self::BotRandom => format!("Rand {seat_num}"),
            Self::BotNit => format!("Nit {seat_num}"),
            Self::BotTrapper => format!("Trapper {seat_num}"),
            Self::BotShark => format!("Shark {seat_num}"),
            Self::BotShover => format!("Shover {seat_num}"),
            Self::BotTilt => format!("Tilt {seat_num}"),
            Self::BotLlm => format!("AI {seat_num}"),
        }
    }

    pub fn is_bot(self) -> bool {
        !matches!(self, Self::Empty | Self::Human)
    }

    pub fn is_llm(self) -> bool {
        self == Self::BotLlm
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
    pub is_winner: bool,
    pub is_pot_eligible: bool,
    pub net_delta_label: String,
    pub net_delta_positive: bool,
    pub llm_model_id: String,
    pub llm_persona: LlmPersona,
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
                    is_winner: false,
                    is_pot_eligible: false,
                    net_delta_label: String::new(),
                    net_delta_positive: true,
                    llm_model_id: OPENROUTER_FREE_ROUTER.to_string(),
                    llm_persona: LlmPersona::Balanced,
                },
                SeatState {
                    id: 2,
                    name: "Shark 2".to_string(),
                    role: SeatRole::BotShark,
                    assigned: true,
                    chips: DEFAULT_STARTING_CHIPS,
                    is_dealer: false,
                    status: "Thinking...".to_string(),
                    is_thinking: true,
                    is_active: false,
                    has_cards: true,
                    is_winner: false,
                    is_pot_eligible: false,
                    net_delta_label: String::new(),
                    net_delta_positive: true,
                    llm_model_id: OPENROUTER_FREE_ROUTER.to_string(),
                    llm_persona: LlmPersona::Balanced,
                },
            ],
            next_id: 3,
        }
    }

    pub fn seats(&self) -> &[SeatState] {
        &self.seats
    }

    pub fn seats_mut(&mut self) -> &mut [SeatState] {
        &mut self.seats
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
            is_winner: false,
            is_pot_eligible: false,
            net_delta_label: String::new(),
            net_delta_positive: true,
            llm_model_id: OPENROUTER_FREE_ROUTER.to_string(),
            llm_persona: LlmPersona::Balanced,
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
        let prev_default = seat.role.default_name(index + 1);
        let trimmed = name.trim();
        let final_name = if trimmed.is_empty() || (seat.role != role && trimmed == prev_default) {
            role.default_name(index + 1)
        } else {
            trimmed.to_string()
        };
        seat.role = role;
        seat.name = final_name.clone();
        seat.assigned = role != SeatRole::Empty;
        Some(final_name)
    }

    pub fn set_seat_llm_config(&mut self, index: usize, model_id: &str, persona: LlmPersona) -> bool {
        let Some(seat) = self.seats.get_mut(index) else {
            return false;
        };
        let trimmed = model_id.trim();
        seat.llm_model_id = if trimmed.is_empty() {
            OPENROUTER_FREE_ROUTER.to_string()
        } else {
            trimmed.to_string()
        };
        seat.llm_persona = persona;
        true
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
                    role_description: SharedString::from(s.role.description()),
                    assigned: s.assigned,
                    orbit_x,
                    orbit_y,
                    chips: s.chips,
                    is_dealer: s.is_dealer,
                    status: SharedString::from(s.status.as_str()),
                    is_thinking: s.is_thinking,
                    is_active: s.is_active,
                    has_cards: s.has_cards,
                    is_winner: s.is_winner,
                    is_pot_eligible: s.is_pot_eligible,
                    net_delta_label: SharedString::from(s.net_delta_label.as_str()),
                    net_delta_positive: s.net_delta_positive,
                    llm_model: SharedString::from(s.llm_model_id.as_str()),
                    llm_persona: SharedString::from(s.llm_persona.as_str()),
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
        assert_eq!(name.as_deref(), Some("AI 3"));
        assert!(roster.can_start());
        assert_eq!(roster.seat(2).unwrap().role, SeatRole::BotLlm);
    }

    #[test]
    fn seat_role_round_trips_with_slint_strings_and_has_descriptions() {
        let roles = [
            SeatRole::Empty,
            SeatRole::Human,
            SeatRole::BotTight,
            SeatRole::BotManiac,
            SeatRole::BotStation,
            SeatRole::BotRandom,
            SeatRole::BotNit,
            SeatRole::BotTrapper,
            SeatRole::BotShark,
            SeatRole::BotShover,
            SeatRole::BotTilt,
            SeatRole::BotLlm,
        ];
        for role in roles {
            assert_eq!(SeatRole::from_slint_str(role.as_slint_str()), role);
            assert!(!role.label().is_empty());
            assert!(!role.description().is_empty());
        }
    }
}
