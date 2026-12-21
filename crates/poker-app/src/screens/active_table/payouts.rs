use poker_engine::Pot;
use slint::SharedString;

use crate::models::seat::seat_orbit;
use crate::{FlyingChipData, PotData};

const SINGLE_POT_STEP_SECS: f32 = 0.90;
const MULTI_POT_STEP_SECS: f32 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PotKind {
    Main = 0,
    Side = 1,
    Uncalled = 2,
}

impl PotKind {
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Enriched presentation model for a single main pot, side pot, or uncalled return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PotDescriptor {
    pub pot_index: usize,
    pub label: String,
    pub amount: u64,
    pub kind: PotKind,
    pub eligible_seats: Vec<usize>,
    pub eligible_names: String,
    pub explanation: String,
    pub awards: Vec<(usize, u64)>,
    pub winner_summary: String,
}

/// Net profit outcome for a seat that won at least one pot (or uncalled return) in the hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatNetOutcome {
    pub gross_awarded: u64,
    pub committed: u64,
    pub net_profit: i64,
    pub status_label: String,
    pub delta_pill: String,
    pub is_positive: bool,
}

impl SeatNetOutcome {
    pub fn from_totals(gross_awarded: u64, committed: u64) -> Self {
        let net_profit = gross_awarded as i64 - committed as i64;
        let (status_label, delta_pill, is_positive) = if net_profit > 0 {
            (
                format!("Won +${net_profit}"),
                format!("+${net_profit}"),
                true,
            )
        } else if net_profit == 0 {
            ("Split ($0)".to_string(), "Even".to_string(), false)
        } else {
            let loss = -net_profit;
            (
                format!("Won ${gross_awarded} (-${loss} net)"),
                format!("-${loss}"),
                false,
            )
        };

        Self {
            gross_awarded,
            committed,
            net_profit,
            status_label,
            delta_pill,
            is_positive,
        }
    }
}

/// Builds human-readable descriptors for all current main/side pots.
///
/// While a hand is still in progress (`!hand_finished`), normal unmatched bets
/// (such as blinds or a pending raise when nobody is all-in, or heads-up) are
/// collapsed into a single `Main Pot` so spurious side-pot pills never appear.
pub fn describe_pots(
    pots: &[Pot],
    seat_names: &[String],
    awards_by_pot: &[(usize, Vec<(usize, u64)>)],
    hand_finished: bool,
    any_all_in: bool,
    non_folded_seats: &[usize],
) -> Vec<PotDescriptor> {
    if pots.is_empty() {
        return Vec::new();
    }

    if !hand_finished && (!any_all_in || non_folded_seats.len() <= 2) {
        let total: u64 = pots.iter().map(|p| p.amount).sum();
        let eligible_names = format_seat_list(non_folded_seats, seat_names);
        return vec![PotDescriptor {
            pot_index: 0,
            label: "Main Pot".to_string(),
            amount: total,
            kind: PotKind::Main,
            eligible_seats: non_folded_seats.to_vec(),
            eligible_names,
            explanation: "All active players compete for the full pot.".to_string(),
            awards: Vec::new(),
            winner_summary: String::new(),
        }];
    }

    let total_pots = pots.len();
    let mut side_number = 0usize;

    pots.iter()
        .enumerate()
        .map(|(idx, pot)| {
            let kind = if idx == 0 {
                PotKind::Main
            } else if total_pots > 1 && pot.eligible_seats.len() == 1 && hand_finished {
                PotKind::Uncalled
            } else {
                PotKind::Side
            };

            let label = match kind {
                PotKind::Main => "Main Pot".to_string(),
                PotKind::Side => {
                    side_number += 1;
                    format!("Side Pot {side_number}")
                }
                PotKind::Uncalled => "Uncalled".to_string(),
            };

            let eligible_names = format_seat_list(&pot.eligible_seats, seat_names);

            let explanation = match kind {
                PotKind::Main if total_pots == 1 => {
                    if pot.eligible_seats.len() == 1 {
                        "Everyone else folded — full pot goes to the remaining player.".to_string()
                    } else {
                        "All active players compete for the full pot.".to_string()
                    }
                }
                PotKind::Main => {
                    "Capped by the shortest all-in stack. Every non-folded player listed can win this pot."
                        .to_string()
                }
                PotKind::Side => {
                    "Extra chips bet above a shorter all-in. Only deeper stacks who matched this tier can win it."
                        .to_string()
                }
                PotKind::Uncalled => {
                    "Unmatched excess chips above all opponents' stacks — returned uncontested."
                        .to_string()
                }
            };

            let awards = awards_by_pot
                .iter()
                .find(|(pot_idx, _)| *pot_idx == idx)
                .map(|(_, a)| a.clone())
                .unwrap_or_default();

            let winner_summary = format_winner_summary(kind, &awards, seat_names);

            PotDescriptor {
                pot_index: idx,
                label,
                amount: pot.amount,
                kind,
                eligible_seats: pot.eligible_seats.clone(),
                eligible_names,
                explanation,
                awards,
                winner_summary,
            }
        })
        .collect()
}

fn seat_name_or_default(seat: usize, seat_names: &[String]) -> String {
    seat_names
        .get(seat)
        .cloned()
        .unwrap_or_else(|| format!("Seat {}", seat + 1))
}

fn format_seat_list(seats: &[usize], seat_names: &[String]) -> String {
    seats
        .iter()
        .map(|&s| seat_name_or_default(s, seat_names))
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_winner_summary(
    kind: PotKind,
    awards: &[(usize, u64)],
    seat_names: &[String],
) -> String {
    if awards.is_empty() {
        return String::new();
    }
    if kind == PotKind::Uncalled && awards.len() == 1 {
        let (seat, amt) = awards[0];
        let name = seat_name_or_default(seat, seat_names);
        return format!("Returned ${amt} to {name}");
    }
    if awards.len() == 1 {
        let (seat, amt) = awards[0];
        let name = seat_name_or_default(seat, seat_names);
        return format!("{name} won ${amt}");
    }
    let parts: Vec<String> = awards
        .iter()
        .map(|&(seat, amt)| {
            let name = seat_name_or_default(seat, seat_names);
            format!("{name} (${amt})")
        })
        .collect();
    format!("Split: {}", parts.join(", "))
}

/// Computes net outcomes per seat from all pot awards and each seat's total committed chips.
pub fn compute_seat_net_outcomes(
    awards_by_pot: &[(usize, Vec<(usize, u64)>)],
    committed_by_seat: &[u64],
) -> Vec<Option<SeatNetOutcome>> {
    let mut gross_by_seat = vec![0u64; committed_by_seat.len()];
    for (_, awards) in awards_by_pot {
        for &(seat, amount) in awards {
            if let Some(slot) = gross_by_seat.get_mut(seat) {
                *slot += amount;
            }
        }
    }

    gross_by_seat
        .into_iter()
        .enumerate()
        .map(|(seat, gross)| {
            if gross == 0 {
                None
            } else {
                let committed = committed_by_seat.get(seat).copied().unwrap_or(0);
                Some(SeatNetOutcome::from_totals(gross, committed))
            }
        })
        .collect()
}

/// Drives pot-by-pot payout animations (flying chip packets + active pot callouts).
#[derive(Debug, Default, Clone)]
pub struct PayoutAnimator {
    steps: Vec<PotDescriptor>,
    active_step: Option<usize>,
    step_progress: f32,
    finished: bool,
}

impl PayoutAnimator {
    pub fn clear(&mut self) {
        self.steps.clear();
        self.active_step = None;
        self.step_progress = 0.0;
        self.finished = false;
    }

    pub fn start(&mut self, steps: Vec<PotDescriptor>) {
        if steps.is_empty() {
            self.clear();
            return;
        }
        self.steps = steps;
        self.active_step = Some(0);
        self.step_progress = 0.0;
        self.finished = false;
    }

    pub fn is_running(&self) -> bool {
        self.active_step.is_some() && !self.finished
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn has_payouts(&self) -> bool {
        !self.steps.is_empty()
    }

    pub fn step_duration_secs(&self) -> f32 {
        if self.steps.len() > 1 {
            MULTI_POT_STEP_SECS
        } else {
            SINGLE_POT_STEP_SECS
        }
    }

    /// Advances the animation clock to `elapsed_secs`. Returns `true` while still playing.
    pub fn sample(&mut self, elapsed_secs: f32) -> bool {
        if self.steps.is_empty() {
            self.finished = true;
            self.active_step = None;
            return false;
        }

        let step_dur = self.step_duration_secs();
        let total_dur = step_dur * self.steps.len() as f32;

        if elapsed_secs >= total_dur {
            self.active_step = None;
            self.step_progress = 1.0;
            self.finished = true;
            return false;
        }

        let idx = ((elapsed_secs / step_dur).floor() as usize).min(self.steps.len() - 1);
        let local_t = ((elapsed_secs - idx as f32 * step_dur) / step_dur).clamp(0.0, 1.0);
        self.active_step = Some(idx);
        self.step_progress = local_t;
        self.finished = false;
        true
    }

    pub fn is_pot_animating(&self, pot_index: usize) -> bool {
        self.active_step
            .and_then(|idx| self.steps.get(idx))
            .is_some_and(|p| p.pot_index == pot_index)
    }

    pub fn is_pot_resolved(&self, pot_index: usize) -> bool {
        if self.finished {
            return self.steps.iter().any(|p| p.pot_index == pot_index);
        }
        let Some(active) = self.active_step else {
            return false;
        };
        self.steps
            .iter()
            .position(|p| p.pot_index == pot_index)
            .is_some_and(|pos| pos < active || (pos == active && self.step_progress >= 0.85))
    }

    /// Seats whose win badge should be visible (revealed as their chip packet arrives).
    pub fn revealed_winner_seats(&self) -> Vec<usize> {
        let mut seats = Vec::new();
        for (idx, step) in self.steps.iter().enumerate() {
            let revealed = self.finished
                || self
                    .active_step
                    .is_some_and(|active| idx < active || (idx == active && self.step_progress >= 0.72));
            if revealed {
                for &(seat, _) in &step.awards {
                    if !seats.contains(&seat) {
                        seats.push(seat);
                    }
                }
            }
        }
        seats
    }

    /// Seats to highlight with the eligible-pot ring (either user-selected pot or currently animating pot).
    pub fn highlighted_eligible_seats(
        &self,
        selected_pot: Option<usize>,
        all_pots: &[PotDescriptor],
    ) -> Vec<usize> {
        if let Some(sel) = selected_pot {
            return all_pots
                .iter()
                .find(|p| p.pot_index == sel)
                .map(|p| p.eligible_seats.clone())
                .unwrap_or_default();
        }
        if let Some(active) = self.active_step
            && let Some(step) = self.steps.get(active)
        {
            return step.eligible_seats.clone();
        }
        Vec::new()
    }

    /// Computes animated flying chip packets for the currently active payout step.
    pub fn flying_chips(&self, seat_count: usize) -> Vec<FlyingChipData> {
        let Some(active) = self.active_step else {
            return Vec::new();
        };
        let Some(step) = self.steps.get(active) else {
            return Vec::new();
        };

        // Fly from t = 0.08..0.82 with cubic ease-out, then fade softly as chips land.
        let flight_t = ((self.step_progress - 0.08) / 0.74).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - flight_t).powi(3);
        let arc_lift = 4.0 * flight_t * (1.0 - flight_t);

        let opacity = if self.step_progress < 0.08 {
            self.step_progress / 0.08
        } else if self.step_progress > 0.84 {
            ((1.0 - self.step_progress) / 0.16).clamp(0.0, 1.0)
        } else {
            1.0
        };

        step.awards
            .iter()
            .map(|&(seat, amount)| {
                let (ox, oy) = seat_orbit(seat, seat_count);
                let label = if step.kind == PotKind::Uncalled {
                    format!("↩ ${amount}")
                } else {
                    format!("+${amount}")
                };
                FlyingChipData {
                    label: SharedString::from(label),
                    kind: step.kind.as_i32(),
                    target_orbit_x: ox,
                    target_orbit_y: oy,
                    progress: eased,
                    arc_lift,
                    opacity,
                }
            })
            .collect()
    }

    /// Callout banner text & kind displayed below the community cards during/after payout.
    pub fn banner(&self, seat_names: &[String]) -> (String, i32) {
        if let Some(active) = self.active_step
            && let Some(step) = self.steps.get(active)
        {
            let prefix = if self.steps.len() > 1 {
                format!("{} (${}) → ", step.label, step.amount)
            } else {
                format!("{} → ", step.label)
            };
            let detail = if step.kind == PotKind::Uncalled && step.awards.len() == 1 {
                let name = seat_name_or_default(step.awards[0].0, seat_names);
                format!("Returned to {name}")
            } else if step.awards.len() == 1 {
                let name = seat_name_or_default(step.awards[0].0, seat_names);
                format!("{name} (${})", step.awards[0].1)
            } else {
                format_winner_summary(step.kind, &step.awards, seat_names)
            };
            return (format!("{prefix}{detail}"), step.kind.as_i32());
        }

        if self.finished && self.steps.len() > 1 {
            let summary = self
                .steps
                .iter()
                .map(|s| format!("{}: {}", s.label, s.winner_summary))
                .collect::<Vec<_>>()
                .join("  •  ");
            return (summary, PotKind::Side.as_i32());
        }

        (String::new(), 0)
    }
}

/// Converts pure-Rust `PotDescriptor`s into Slint `PotData` rows.
pub fn to_slint_pots(
    descriptors: &[PotDescriptor],
    animator: &PayoutAnimator,
    selected_pot: Option<usize>,
) -> Vec<PotData> {
    descriptors
        .iter()
        .map(|d| PotData {
            index: d.pot_index as i32,
            label: SharedString::from(d.label.as_str()),
            amount: d.amount as i32,
            kind: d.kind.as_i32(),
            eligible_names: SharedString::from(d.eligible_names.as_str()),
            explanation: SharedString::from(d.explanation.as_str()),
            winner_summary: SharedString::from(d.winner_summary.as_str()),
            is_resolved: animator.is_pot_resolved(d.pot_index),
            is_animating: animator.is_pot_animating(d.pot_index),
            is_selected: selected_pot == Some(d.pot_index),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_outcome_handles_all_in_fold_profit_split_and_partial_side_pot() {
        // All-in $1000, opponent in BB ($20) folds -> gross $1020, committed $1000 => net +$20.
        let fold_win = SeatNetOutcome::from_totals(1020, 1000);
        assert_eq!(fold_win.net_profit, 20);
        assert_eq!(fold_win.status_label, "Won +$20");
        assert_eq!(fold_win.delta_pill, "+$20");
        assert!(fold_win.is_positive);

        // Exact split -> gross $100, committed $100 => net $0.
        let split = SeatNetOutcome::from_totals(100, 100);
        assert_eq!(split.net_profit, 0);
        assert_eq!(split.status_label, "Split ($0)");
        assert_eq!(split.delta_pill, "Even");
        assert!(!split.is_positive);

        // Lost main pot, won smaller side pot -> gross $400, committed $1000 => net -$600.
        let side_only = SeatNetOutcome::from_totals(400, 1000);
        assert_eq!(side_only.net_profit, -600);
        assert_eq!(side_only.status_label, "Won $400 (-$600 net)");
        assert_eq!(side_only.delta_pill, "-$600");
        assert!(!side_only.is_positive);
    }

    #[test]
    fn describe_pots_classifies_main_side_and_uncalled_pots() {
        let pots = vec![
            Pot {
                amount: 300,
                eligible_seats: vec![0, 1, 2],
            },
            Pot {
                amount: 400,
                eligible_seats: vec![0, 2],
            },
            Pot {
                amount: 200,
                eligible_seats: vec![2],
            },
        ];
        let names = vec!["Alice".into(), "Bob".into(), "Carol".into()];
        let awards = vec![
            (0, vec![(1, 300)]),
            (1, vec![(0, 200), (2, 200)]),
            (2, vec![(2, 200)]),
        ];

        let desc = describe_pots(&pots, &names, &awards, true, true, &[0, 1, 2]);
        assert_eq!(desc.len(), 3);
        assert_eq!(desc[0].label, "Main Pot");
        assert_eq!(desc[0].kind, PotKind::Main);
        assert_eq!(desc[0].winner_summary, "Bob won $300");

        assert_eq!(desc[1].label, "Side Pot 1");
        assert_eq!(desc[1].kind, PotKind::Side);
        assert_eq!(desc[1].winner_summary, "Split: Alice ($200), Carol ($200)");

        assert_eq!(desc[2].label, "Uncalled");
        assert_eq!(desc[2].kind, PotKind::Uncalled);
        assert_eq!(desc[2].winner_summary, "Returned $200 to Carol");
    }

    #[test]
    fn payout_animator_steps_through_multiple_pots_and_completes() {
        let pots = vec![
            Pot {
                amount: 300,
                eligible_seats: vec![0, 1, 2],
            },
            Pot {
                amount: 400,
                eligible_seats: vec![0, 2],
            },
        ];
        let names = vec!["Alice".into(), "Bob".into(), "Carol".into()];
        let awards = vec![(0, vec![(1, 300)]), (1, vec![(2, 400)])];
        let desc = describe_pots(&pots, &names, &awards, true, true, &[0, 1, 2]);

        let mut anim = PayoutAnimator::default();
        anim.start(desc.clone());
        assert!(anim.is_running());
        assert!(anim.is_pot_animating(0));
        assert!(!anim.is_pot_animating(1));

        // Mid-way through pot 0: flying chip toward Bob (seat 1).
        assert!(anim.sample(0.5));
        let chips = anim.flying_chips(3);
        assert_eq!(chips.len(), 1);
        assert_eq!(chips[0].label.as_str(), "+$300");

        // Advance into pot 1: pot 0 is resolved, pot 1 is animating.
        assert!(anim.sample(1.6));
        assert!(anim.is_pot_resolved(0));
        assert!(anim.is_pot_animating(1));
        assert!(anim.revealed_winner_seats().contains(&1));

        // Finish animation.
        assert!(!anim.sample(3.0));
        assert!(anim.is_finished());
        assert!(anim.flying_chips(3).is_empty());
        assert!(anim.is_pot_resolved(1));
        assert_eq!(anim.revealed_winner_seats(), vec![1, 2]);
    }
}
