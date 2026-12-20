use std::cell::RefCell;
use std::f32::consts::PI;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

slint::include_modules!();

const MAX_SEATS: usize = 9;
const MIN_SEATS: usize = 2;

#[derive(Clone)]
struct SeatState {
    id: i32,
    name: String,
    role: String,
    assigned: bool,
    chips: i32,
    is_dealer: bool,
    status: String,
    is_thinking: bool,
    is_active: bool,
}

fn role_label(role: &str) -> &'static str {
    match role {
        "human" => "Local Player",
        "bot-tight" => "Tight Bot",
        "bot-aggro" => "Aggro Bot",
        "bot-random" => "Random Bot",
        "bot-llm" => "LLM Bot",
        _ => "Unassigned",
    }
}

fn default_name_for_role(role: &str, seat_num: usize) -> String {
    match role {
        "human" => format!("Player {seat_num}"),
        "bot-tight" => format!("TightBot {seat_num}"),
        "bot-aggro" => format!("AggroBot {seat_num}"),
        "bot-random" => format!("RandBot {seat_num}"),
        "bot-llm" => format!("LLM Bot {seat_num}"),
        _ => format!("Seat {seat_num}"),
    }
}

/// Computes evenly distributed normalized `(x, y)` coordinates around the oval table.
/// Seat 0 starts at the bottom-center (6 o'clock) and seats proceed clockwise.
fn seat_position(index: usize, count: usize) -> (f32, f32) {
    let angle = PI / 2.0 + (2.0 * PI * index as f32) / (count.max(1) as f32);
    let rx = 0.40_f32;
    let ry = 0.37_f32;
    let x = 0.5 + rx * angle.cos();
    let y = 0.5 + ry * angle.sin();
    (x, y)
}

fn build_seat_model(seats: &[SeatState]) -> ModelRc<SeatData> {
    let count = seats.len();
    let items: Vec<SeatData> = seats
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (x_frac, y_frac) = seat_position(i, count);
            SeatData {
                id: s.id,
                name: SharedString::from(s.name.as_str()),
                role: SharedString::from(s.role.as_str()),
                role_label: SharedString::from(role_label(&s.role)),
                assigned: s.assigned,
                x_frac,
                y_frac,
                chips: s.chips,
                is_dealer: s.is_dealer,
                status: SharedString::from(s.status.as_str()),
                is_thinking: s.is_thinking,
                is_active: s.is_active,
            }
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn make_card(rank: &str, suit_index: i32, face_up: bool, dealt: bool) -> CardData {
    let suit = match suit_index {
        0 => "♠",
        1 => "♥",
        2 => "♦",
        _ => "♣",
    };
    CardData {
        rank: SharedString::from(rank),
        suit: SharedString::from(suit),
        suit_index,
        face_up,
        dealt,
    }
}

fn sample_board(dealt_count: usize) -> ModelRc<CardData> {
    let deck = [
        ("K", 1), // K♥
        ("Q", 2), // Q♦
        ("10", 0), // 10♠
        ("7", 3), // 7♣
        ("A", 0), // A♠
    ];
    let cards: Vec<CardData> = deck
        .iter()
        .enumerate()
        .map(|(i, (rank, suit_idx))| {
            let dealt = i < dealt_count;
            make_card(rank, *suit_idx, dealt, dealt)
        })
        .collect();
    ModelRc::new(VecModel::from(cards))
}

fn sample_hole_pair(index: usize) -> (CardData, CardData) {
    let pairs = [
        (("A", 0), ("K", 1)),  // A♠ K♥
        (("Q", 2), ("Q", 3)),  // Q♦ Q♣
        (("J", 1), ("10", 1)), // J♥ 10♥
        (("9", 3), ("8", 2)),  // 9♣ 8♦
    ];
    let ((r1, s1), (r2, s2)) = pairs[index % pairs.len()];
    (make_card(r1, s1, false, true), make_card(r2, s2, false, true))
}

fn sync_seats_to_ui(ui: &AppWindow, seats: &[SeatState]) {
    let unassigned = seats.iter().filter(|s| !s.assigned).count() as i32;
    ui.set_seats(build_seat_model(seats));
    ui.set_unassigned_count(unassigned);
    ui.set_can_start(unassigned == 0 && seats.len() >= MIN_SEATS);
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;

    // Start with 2 filled seats by default
    let seats = Rc::new(RefCell::new(vec![
        SeatState {
            id: 1,
            name: "Player 1".to_string(),
            role: "human".to_string(),
            assigned: true,
            chips: 1000,
            is_dealer: true,
            status: String::new(),
            is_thinking: false,
            is_active: true,
        },
        SeatState {
            id: 2,
            name: "TightBot 2".to_string(),
            role: "bot-tight".to_string(),
            assigned: true,
            chips: 1000,
            is_dealer: false,
            status: "Thinking...".to_string(),
            is_thinking: true,
            is_active: false,
        },
    ]));
    let next_id = Rc::new(RefCell::new(3_i32));
    let dealt_count = Rc::new(RefCell::new(3_usize)); // Start with flop visible for immediate animation play
    let hole_index = Rc::new(RefCell::new(0_usize));
    let hand_log = Rc::new(RefCell::new(vec![
        SharedString::from("Hand #1 — Prototype Sandbox (no engine running yet)"),
        SharedString::from("• Blinds posted: $10 / $20"),
        SharedString::from("• Flop dealt: K♥ Q♦ 10♠"),
        SharedString::from("• Tip: Hover & click your bottom-middle hole cards to test animations!"),
    ]));

    sync_seats_to_ui(&ui, &seats.borrow());
    ui.set_community_cards(sample_board(*dealt_count.borrow()));
    let (h1, h2) = sample_hole_pair(0);
    ui.set_hole_left(h1);
    ui.set_hole_right(h2);
    ui.set_hand_log(ModelRc::new(VecModel::from(hand_log.borrow().clone())));

    // + Add Empty Seat
    {
        let ui_weak = ui.as_weak();
        let seats = seats.clone();
        let next_id = next_id.clone();
        ui.on_add_seat(move || {
            let mut seats_mut = seats.borrow_mut();
            if seats_mut.len() >= MAX_SEATS {
                return;
            }
            let id = {
                let mut nid = next_id.borrow_mut();
                let current = *nid;
                *nid += 1;
                current
            };
            seats_mut.push(SeatState {
                id,
                name: String::new(),
                role: "empty".to_string(),
                assigned: false,
                chips: 1000,
                is_dealer: false,
                status: String::new(),
                is_thinking: false,
                is_active: false,
            });
            if let Some(ui) = ui_weak.upgrade() {
                sync_seats_to_ui(&ui, &seats_mut);
            }
        });
    }

    // Remove Seat
    {
        let ui_weak = ui.as_weak();
        let seats = seats.clone();
        ui.on_remove_seat(move |idx| {
            let mut seats_mut = seats.borrow_mut();
            let idx = idx as usize;
            if seats_mut.len() > MIN_SEATS && idx < seats_mut.len() {
                seats_mut.remove(idx);
                if let Some(ui) = ui_weak.upgrade() {
                    sync_seats_to_ui(&ui, &seats_mut);
                }
            }
        });
    }

    // Select Seat (opens popover and populates edit-name)
    {
        let ui_weak = ui.as_weak();
        let seats = seats.clone();
        ui.on_select_seat(move |idx| {
            let seats_ref = seats.borrow();
            if let Some(seat) = seats_ref.get(idx as usize)
                && let Some(ui) = ui_weak.upgrade()
            {
                ui.set_selected_seat_index(idx);
                ui.set_edit_name(SharedString::from(seat.name.as_str()));
            }
        });
    }

    // Assign Seat Role & Name
    {
        let ui_weak = ui.as_weak();
        let seats = seats.clone();
        ui.on_assign_seat(move |idx, role, name| {
            let mut seats_mut = seats.borrow_mut();
            let idx_usize = idx as usize;
            if let Some(seat) = seats_mut.get_mut(idx_usize) {
                let role_str = role.to_string();
                let trimmed = name.trim().to_string();
                let final_name = if trimmed.is_empty() {
                    default_name_for_role(&role_str, idx_usize + 1)
                } else {
                    trimmed
                };
                seat.role = role_str;
                seat.name = final_name.clone();
                seat.assigned = true;

                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_edit_name(SharedString::from(final_name.as_str()));
                    sync_seats_to_ui(&ui, &seats_mut);
                }
            }
        });
    }

    // Start Table (populate mock active-table badges)
    {
        let ui_weak = ui.as_weak();
        let seats = seats.clone();
        ui.on_start_table(move || {
            let mut seats_mut = seats.borrow_mut();
            for (i, seat) in seats_mut.iter_mut().enumerate() {
                seat.chips = 1000;
                seat.is_dealer = i == 0;
                seat.is_active = i == 0;
                seat.is_thinking = i == 1 && seat.role != "human";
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
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_hole_revealed(false);
                sync_seats_to_ui(&ui, &seats_mut);
            }
        });
    }

    // Deal Next Street (0 -> 3 Flop -> 4 Turn -> 5 River -> 0)
    {
        let ui_weak = ui.as_weak();
        let dealt_count = dealt_count.clone();
        ui.on_deal_next_street(move || {
            let mut count = dealt_count.borrow_mut();
            *count = match *count {
                0 => 3,
                3 => 4,
                4 => 5,
                _ => 0,
            };
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_community_cards(sample_board(*count));
            }
        });
    }

    // Reset Board
    {
        let ui_weak = ui.as_weak();
        let dealt_count = dealt_count.clone();
        ui.on_reset_board(move || {
            *dealt_count.borrow_mut() = 0;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_community_cards(sample_board(0));
            }
        });
    }

    // Swap Hole Cards
    {
        let ui_weak = ui.as_weak();
        let hole_index = hole_index.clone();
        ui.on_cycle_hole_cards(move || {
            let mut idx = hole_index.borrow_mut();
            *idx = (*idx + 1) % 4;
            let (h1, h2) = sample_hole_pair(*idx);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_hole_left(h1);
                ui.set_hole_right(h2);
            }
        });
    }

    // Mock Action (appends to hand log so buttons give visible feedback)
    {
        let ui_weak = ui.as_weak();
        let hand_log = hand_log.clone();
        ui.on_mock_action(move |action| {
            let mut log = hand_log.borrow_mut();
            log.push(SharedString::from(format!("• Player clicked: {action}")));
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_hand_log(ModelRc::new(VecModel::from(log.clone())));
            }
        });
    }

    ui.run()
}
