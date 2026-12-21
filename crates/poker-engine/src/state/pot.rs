//! Main pot and side-pot construction and showdown payout resolution.

use crate::eval::HandRank;
use crate::state::SeatId;

/// A seat's total chip commitment and fold status in the current hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeatContribution {
    pub seat: SeatId,
    pub committed: u64,
    pub folded: bool,
}

/// A single main pot or side pot with the seats eligible to win it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pot {
    pub amount: u64,
    pub eligible_seats: Vec<SeatId>,
}

/// Resolved payout for a single pot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PotPayout {
    pub pot_index: usize,
    pub amount: u64,
    /// Winning seats and the exact chips awarded to each.
    pub awards: Vec<(SeatId, u64)>,
}

/// Builds the main pot and any side pots from per-seat total contributions.
///
/// Consecutive contribution tiers with the exact same set of eligible (non-folded)
/// seats are merged into a single pot, so dead money from folded players never
/// creates spurious side pots.
pub fn build_pots(contributions: &[SeatContribution]) -> Vec<Pot> {
    let mut levels: Vec<u64> = contributions
        .iter()
        .filter(|c| c.committed > 0)
        .map(|c| c.committed)
        .collect();
    levels.sort_unstable();
    levels.dedup();

    let mut pots: Vec<Pot> = Vec::new();
    let mut prev_level = 0u64;

    for level in levels {
        let slice_height = level - prev_level;
        let contributor_count = contributions
            .iter()
            .filter(|c| c.committed >= level)
            .count() as u64;
        let slice_amount = slice_height * contributor_count;

        let mut eligible_seats: Vec<SeatId> = contributions
            .iter()
            .filter(|c| !c.folded && c.committed >= level)
            .map(|c| c.seat)
            .collect();
        eligible_seats.sort_unstable();

        if slice_amount > 0 {
            if let Some(last) = pots.last_mut()
                && last.eligible_seats == eligible_seats
            {
                last.amount += slice_amount;
            } else {
                pots.push(Pot {
                    amount: slice_amount,
                    eligible_seats,
                });
            }
        }

        prev_level = level;
    }

    pots
}

/// Resolves payouts for each pot using evaluated `hand_ranks`.
///
/// - If a pot has only one eligible seat (e.g., all other players folded, or an
///   uncalled excess bet), that seat wins the full pot without needing a `HandRank`.
/// - On a tie among multiple winners, the pot is split evenly and any odd chip(s)
///   are awarded one each to the winning seats appearing earliest in
///   `seat_order_from_left_of_button` (clockwise starting left of the dealer button).
pub fn resolve_pots(
    pots: &[Pot],
    hand_ranks: &[(SeatId, HandRank)],
    seat_order_from_left_of_button: &[SeatId],
) -> Vec<PotPayout> {
    let mut payouts = Vec::with_capacity(pots.len());

    for (pot_index, pot) in pots.iter().enumerate() {
        if pot.amount == 0 || pot.eligible_seats.is_empty() {
            continue;
        }

        if pot.eligible_seats.len() == 1 {
            let winner = pot.eligible_seats[0];
            payouts.push(PotPayout {
                pot_index,
                amount: pot.amount,
                awards: vec![(winner, pot.amount)],
            });
            continue;
        }

        // Find the strongest hand rank among eligible seats.
        let mut best_rank: Option<HandRank> = None;
        let mut winners: Vec<SeatId> = Vec::new();

        for &seat in &pot.eligible_seats {
            let Some(&(_, rank)) = hand_ranks.iter().find(|&&(s, _)| s == seat) else {
                continue;
            };
            match best_rank {
                None => {
                    best_rank = Some(rank);
                    winners.push(seat);
                }
                Some(best) if rank > best => {
                    best_rank = Some(rank);
                    winners.clear();
                    winners.push(seat);
                }
                Some(best) if rank == best => {
                    winners.push(seat);
                }
                Some(_) => {}
            }
        }

        if winners.is_empty() {
            continue;
        }

        // Order winners clockwise starting left of the dealer button for odd-chip distribution.
        winners.sort_by_key(|seat| {
            seat_order_from_left_of_button
                .iter()
                .position(|s| s == seat)
                .unwrap_or(usize::MAX)
        });

        let winner_count = winners.len() as u64;
        let base_share = pot.amount / winner_count;
        let remainder = (pot.amount % winner_count) as usize;

        let awards = winners
            .into_iter()
            .enumerate()
            .map(|(idx, seat)| {
                let extra = u64::from(idx < remainder);
                (seat, base_share + extra)
            })
            .collect();

        payouts.push(PotPayout {
            pot_index,
            amount: pot.amount,
            awards,
        });
    }

    payouts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::HandCategory;

    fn rank(cat: HandCategory, kicker: u8) -> HandRank {
        HandRank::new(cat, [kicker, 0, 0, 0, 0])
    }

    #[test]
    fn single_main_pot_with_folded_dead_money_merges_cleanly() {
        let contributions = [
            SeatContribution {
                seat: 0,
                committed: 20,
                folded: true,
            },
            SeatContribution {
                seat: 1,
                committed: 100,
                folded: false,
            },
            SeatContribution {
                seat: 2,
                committed: 100,
                folded: false,
            },
        ];

        let pots = build_pots(&contributions);
        assert_eq!(
            pots,
            vec![Pot {
                amount: 220,
                eligible_seats: vec![1, 2],
            }]
        );
    }

    #[test]
    fn multi_way_all_in_creates_exact_main_and_side_pots() {
        // Seat 0 all-in 50, Seat 1 folded after posting 25, Seat 2 all-in 150, Seat 3 calls 150.
        let contributions = [
            SeatContribution {
                seat: 0,
                committed: 50,
                folded: false,
            },
            SeatContribution {
                seat: 1,
                committed: 25,
                folded: true,
            },
            SeatContribution {
                seat: 2,
                committed: 150,
                folded: false,
            },
            SeatContribution {
                seat: 3,
                committed: 150,
                folded: false,
            },
        ];

        let pots = build_pots(&contributions);
        assert_eq!(
            pots,
            vec![
                // Main pot: 25*4 (from all 4) + 25*3 (from 0, 2, 3) = 175; eligible: 0, 2, 3.
                Pot {
                    amount: 175,
                    eligible_seats: vec![0, 2, 3],
                },
                // Side pot: 100*2 (from 2, 3) = 200; eligible: 2, 3.
                Pot {
                    amount: 200,
                    eligible_seats: vec![2, 3],
                },
            ]
        );

        // Seat 0 has the best hand (Flush), Seat 3 beats Seat 2 (Two Pair > One Pair).
        let ranks = [
            (0, rank(HandCategory::Flush, 14)),
            (2, rank(HandCategory::OnePair, 10)),
            (3, rank(HandCategory::TwoPair, 13)),
        ];
        let payouts = resolve_pots(&pots, &ranks, &[1, 2, 3, 0]);
        assert_eq!(
            payouts,
            vec![
                PotPayout {
                    pot_index: 0,
                    amount: 175,
                    awards: vec![(0, 175)],
                },
                PotPayout {
                    pot_index: 1,
                    amount: 200,
                    awards: vec![(3, 200)],
                },
            ]
        );
    }

    #[test]
    fn split_pot_awards_odd_chip_clockwise_from_left_of_button() {
        let pots = vec![Pot {
            amount: 101,
            eligible_seats: vec![0, 1, 2],
        }];

        // Seats 0 and 2 tie for the best hand.
        let ranks = [
            (0, rank(HandCategory::Straight, 10)),
            (1, rank(HandCategory::OnePair, 14)),
            (2, rank(HandCategory::Straight, 10)),
        ];

        // Dealer is seat 1, so clockwise order from left of button is [2, 0, 1].
        // Seat 2 gets the odd chip (51), seat 0 gets 50.
        let payouts = resolve_pots(&pots, &ranks, &[2, 0, 1]);
        assert_eq!(
            payouts,
            vec![PotPayout {
                pot_index: 0,
                amount: 101,
                awards: vec![(2, 51), (0, 50)],
            }]
        );
    }

    #[test]
    fn three_way_split_with_two_odd_chips_conserves_total() {
        let pots = vec![Pot {
            amount: 101,
            eligible_seats: vec![0, 1, 2],
        }];
        let tied = rank(HandCategory::FullHouse, 12);
        let ranks = [(0, tied), (1, tied), (2, tied)];

        // Clockwise from left of button: [1, 2, 0] -> seats 1 and 2 get 34, seat 0 gets 33.
        let payouts = resolve_pots(&pots, &ranks, &[1, 2, 0]);
        assert_eq!(
            payouts[0].awards,
            vec![(1, 34), (2, 34), (0, 33)]
        );
        let total: u64 = payouts[0].awards.iter().map(|&(_, amt)| amt).sum();
        assert_eq!(total, 101);
    }

    #[test]
    fn uncontested_pot_awards_without_hand_ranks() {
        let contributions = [
            SeatContribution {
                seat: 0,
                committed: 30,
                folded: true,
            },
            SeatContribution {
                seat: 1,
                committed: 60,
                folded: false,
            },
        ];

        let pots = build_pots(&contributions);
        let payouts = resolve_pots(&pots, &[], &[0, 1]);
        assert_eq!(
            payouts,
            vec![PotPayout {
                pot_index: 0,
                amount: 90,
                awards: vec![(1, 90)],
            }]
        );
    }
}
