use poker_engine::Pot;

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

/// Net profit/loss outcome for a seat that participated (committed chips or won a pot) in the hand.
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
        } else if gross_awarded == 0 {
            let loss = -net_profit;
            (format!("Lost -${loss}"), format!("-${loss}"), false)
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
            let committed = committed_by_seat.get(seat).copied().unwrap_or(0);
            if gross == 0 && committed == 0 {
                None
            } else {
                Some(SeatNetOutcome::from_totals(gross, committed))
            }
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

        // Pure net loss (won $0 after committing $120) -> -$120.
        let pure_loss = SeatNetOutcome::from_totals(0, 120);
        assert_eq!(pure_loss.net_profit, -120);
        assert_eq!(pure_loss.status_label, "Lost -$120");
        assert_eq!(pure_loss.delta_pill, "-$120");
        assert!(!pure_loss.is_positive);

        let outcomes = compute_seat_net_outcomes(&[(0, vec![(0, 240)])], &[120, 120, 0]);
        assert_eq!(outcomes[0].as_ref().unwrap().net_profit, 120);
        assert_eq!(outcomes[1].as_ref().unwrap().net_profit, -120);
        assert!(outcomes[2].is_none());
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
}
