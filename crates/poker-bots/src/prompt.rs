//! Sanitized `PlayerView` -> LLM prompt builder and personality presets.

use poker_engine::{Card, LegalActions, PlayerAction, PlayerView, SeatStatus};

/// Configurable playstyle persona for an LLM poker seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LlmPersona {
    #[default]
    Balanced,
    AggressiveShark,
    TightRock,
    ChaosBluffer,
}

impl LlmPersona {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::AggressiveShark => "aggro",
            Self::TightRock => "tight",
            Self::ChaosBluffer => "chaos",
        }
    }

    pub fn from_str_id(s: &str) -> Self {
        match s {
            "aggro" => Self::AggressiveShark,
            "tight" => Self::TightRock,
            "chaos" => Self::ChaosBluffer,
            _ => Self::Balanced,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced Pro",
            Self::AggressiveShark => "Aggressive Shark",
            Self::TightRock => "Tight Rock",
            Self::ChaosBluffer => "Chaos Bluffer",
        }
    }

    pub fn temperature(self) -> f32 {
        match self {
            Self::Balanced => 0.35,
            Self::AggressiveShark => 0.5,
            Self::TightRock => 0.2,
            Self::ChaosBluffer => 0.75,
        }
    }

    fn style_guidance(self) -> &'static str {
        match self {
            Self::Balanced => {
                "Play solid, balanced No-Limit Hold'em: respect pot odds, position, and stack depth."
            }
            Self::AggressiveShark => {
                "Play like a fearless aggressive shark: pressure weak checks, 3-bet in position, and semi-bluff draws."
            }
            Self::TightRock => {
                "Play like a patient, disciplined rock: fold marginal hands under pressure and bet strongly with premium hands."
            }
            Self::ChaosBluffer => {
                "Play like a creative, unpredictable gambler: mix in bold bluffs, weird bet sizes, and tricky plays."
            }
        }
    }
}

/// Builds `(system_prompt, user_prompt)` from a sanitized [`PlayerView`].
///
/// Opponents' unrevealed hole cards are never present in `PlayerView` and therefore
/// can never be leaked into the prompt.
pub fn build_poker_prompt(view: &PlayerView, persona: LlmPersona) -> (String, String) {
    let system = format!(
        "You are a No-Limit Texas Hold'em poker player. {} \
         Respond ONLY with a single compact JSON object (no markdown fences) using this exact schema: \
         {{\"thought\":\"<1-2 short lively sentences of your real-time table thinking>\",\"action\":\"fold\"|\"check\"|\"call\"|\"bet\"|\"raise\",\"amount\":<integer or null>}}. \
         Put \"thought\" FIRST. Choose ONLY from the listed legal actions. \
         For \"bet\" or \"raise\", \"amount\" MUST be an integer within the given [min, max] range.",
        persona.style_guidance()
    );

    let mut out = String::with_capacity(640);
    let viewer_name = view
        .seats
        .iter()
        .find(|s| s.seat == view.viewer)
        .map_or("You", |s| s.name.as_str());
    let street_label = view
        .street
        .map_or("Preflop", |s| match s {
            poker_engine::Street::Preflop => "Preflop",
            poker_engine::Street::Flop => "Flop",
            poker_engine::Street::Turn => "Turn",
            poker_engine::Street::River => "River",
        });
    let pot_total: u64 = view.pots.iter().map(|p| p.amount).sum();

    out.push_str(&format!(
        "Hand #{} | Street: {} | Blinds: {}/{} (Ante {}) | Pot: {}\n",
        view.hand_number,
        street_label,
        view.blinds.small_blind,
        view.blinds.big_blind,
        view.blinds.ante,
        pot_total
    ));

    out.push_str(&format!(
        "You: {} (Seat {}) | Hole Cards: {}\n",
        viewer_name,
        view.viewer,
        format_cards(&view.hole_cards)
    ));
    out.push_str(&format!(
        "Board: {}\n",
        if view.board.is_empty() {
            "(none yet)".to_string()
        } else {
            format_cards(&view.board)
        }
    ));

    out.push_str("Seats:\n");
    for seat in &view.seats {
        if seat.status == SeatStatus::Eliminated {
            continue;
        }
        let tag = if seat.seat == view.viewer { " [YOU]" } else { "" };
        let dlr = if seat.seat == view.dealer { " (D)" } else { "" };
        let st = match seat.status {
            SeatStatus::Active => "active",
            SeatStatus::Folded => "folded",
            SeatStatus::AllIn => "ALL-IN",
            SeatStatus::Eliminated => "out",
        };
        out.push_str(&format!(
            "- Seat {} {}{}{}: stack={}, street_bet={}, status={}\n",
            seat.seat, seat.name, tag, dlr, seat.stack, seat.committed_this_street, st
        ));
    }

    if !view.action_history.is_empty() {
        out.push_str("Actions this hand:\n");
        let recent_start = view.action_history.len().saturating_sub(14);
        for rec in &view.action_history[recent_start..] {
            let name = view
                .seats
                .iter()
                .find(|s| s.seat == rec.seat)
                .map_or("?", |s| s.name.as_str());
            let act = format_action(rec.action);
            out.push_str(&format!("- {:?}: {} {}\n", rec.street, name, act));
        }
    }

    if let Some(legal) = view.legal_actions {
        out.push_str("Legal actions: ");
        out.push_str(&format_legal_actions(legal));
        out.push('\n');
    }

    (system, out)
}

fn format_cards(cards: &[Card]) -> String {
    cards
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_action(action: PlayerAction) -> String {
    match action {
        PlayerAction::Fold => "folds".to_string(),
        PlayerAction::Check => "checks".to_string(),
        PlayerAction::Call => "calls".to_string(),
        PlayerAction::Bet(a) => format!("bets {a}"),
        PlayerAction::Raise(a) => format!("raises to {a}"),
    }
}

fn format_legal_actions(legal: LegalActions) -> String {
    let mut parts = Vec::new();
    if legal.can_fold {
        parts.push("fold".to_string());
    }
    if legal.can_check {
        parts.push("check".to_string());
    }
    if let Some(amt) = legal.call_amount {
        parts.push(format!("call ({amt})"));
    }
    if let Some(r) = legal.bet_range {
        parts.push(format!("bet [min={}, max={}]", r.min, r.max));
    }
    if let Some(r) = legal.raise_range {
        parts.push(format!("raise [min={}, max={}]", r.min, r.max));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use poker_engine::{BlindSchedule, ForcedBets, Table, TableConfig, TexasHoldem};
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;

    #[test]
    fn prompt_contains_viewer_cards_and_never_leaks_opponent_cards() {
        let mut rng = StdRng::seed_from_u64(99);
        let mut table = Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["Alice".into(), "Bob".into()],
            starting_stack: 1000,
            blind_schedule: BlindSchedule::fixed(ForcedBets::blinds(10, 20)),
        })
        .expect("table");
        table.start_hand(&mut rng).expect("start");

        let acting = match table.phase() {
            poker_engine::TablePhase::AwaitingAction(s) => s,
            other => panic!("unexpected phase: {other:?}"),
        };
        let other = 1 - acting;
        let opp_cards = table.player_view(other).hole_cards;
        let view = table.player_view(acting);

        let (sys, usr) = build_poker_prompt(&view, LlmPersona::AggressiveShark);
        assert!(sys.contains("JSON"));
        for c in &view.hole_cards {
            assert!(usr.contains(&c.to_string()));
        }
        for c in &opp_cards {
            assert!(!usr.contains(&c.to_string()), "leaked opponent card {c}");
        }
        assert!(usr.contains("Legal actions:"));
    }
}
