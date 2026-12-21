//! Multi-hand Sit-and-Go / tournament table state machine.

use rand::Rng;

use crate::rules::{BlindSchedule, ForcedBets, Variant};
use crate::state::SeatId;
use crate::state::action::{EngineError, LegalActions, PlayerAction};
use crate::state::event::GameEvent;
use crate::state::hand::HandState;
use crate::state::view::{PlayerView, PublicSeatView, SeatStatus};

/// Configuration for creating a new Sit-and-Go poker table.
#[derive(Debug, Clone)]
pub struct TableConfig<V: Variant> {
    pub variant: V,
    pub player_names: Vec<String>,
    pub starting_stack: u64,
    pub blind_schedule: BlindSchedule,
}

/// High-level lifecycle phase of a [`Table`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TablePhase {
    /// Ready for the caller to invoke [`Table::start_hand`].
    BetweenHands,
    /// Waiting for `SeatId` to submit a [`PlayerAction`] via [`Table::apply_action`].
    AwaitingAction(SeatId),
    /// Only one player retains chips; the tournament is complete.
    Finished { winner: SeatId },
}

/// Persistent seat state across hands of a Sit-and-Go table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSeat {
    pub seat: SeatId,
    pub name: String,
    pub stack: u64,
    /// `None` while still in the tournament; `Some(1)` for the winner, `Some(2..=N)` when eliminated.
    pub finish_place: Option<usize>,
}

impl TableSeat {
    pub fn is_eliminated(&self) -> bool {
        self.finish_place.is_some() && self.stack == 0
    }
}

/// Synchronous, step-driven multi-hand Sit-and-Go poker table.
#[derive(Debug, Clone)]
pub struct Table<V: Variant> {
    variant: V,
    seats: Vec<TableSeat>,
    blind_schedule: BlindSchedule,
    dealer: SeatId,
    hand_number: u64,
    current_hand: Option<HandState>,
    winner: Option<SeatId>,
}

impl<V: Variant> Table<V> {
    /// Creates a new Sit-and-Go table from `config`.
    pub fn new(config: TableConfig<V>) -> Result<Self, EngineError> {
        let count = config.player_names.len();
        if !(2..=9).contains(&count) {
            return Err(EngineError::InvalidConfig(format!(
                "table requires between 2 and 9 players, got {count}"
            )));
        }
        if config.starting_stack == 0 {
            return Err(EngineError::InvalidConfig(
                "starting_stack must be greater than 0".to_string(),
            ));
        }

        let seats = config
            .player_names
            .into_iter()
            .enumerate()
            .map(|(seat, name)| TableSeat {
                seat,
                name,
                stack: config.starting_stack,
                finish_place: None,
            })
            .collect();

        Ok(Self {
            variant: config.variant,
            seats,
            blind_schedule: config.blind_schedule,
            dealer: 0,
            hand_number: 0,
            current_hand: None,
            winner: None,
        })
    }

    pub fn variant(&self) -> &V {
        &self.variant
    }

    pub fn seats(&self) -> &[TableSeat] {
        &self.seats
    }

    pub fn dealer(&self) -> SeatId {
        self.dealer
    }

    pub fn hand_number(&self) -> u64 {
        self.hand_number
    }

    pub fn phase(&self) -> TablePhase {
        if let Some(winner) = self.winner {
            return TablePhase::Finished { winner };
        }
        if let Some(hand) = &self.current_hand
            && let Some(acting) = hand.acting_seat()
        {
            return TablePhase::AwaitingAction(acting);
        }
        TablePhase::BetweenHands
    }

    /// Returns the legal actions for `seat` if it is currently their turn.
    pub fn legal_actions(&self, seat: SeatId) -> Option<LegalActions> {
        let hand = self.current_hand.as_ref()?;
        if hand.is_finished() {
            return None;
        }
        hand.legal_actions(seat)
    }

    /// Starts the next hand, rotating the dealer button and advancing blinds per the schedule.
    pub fn start_hand<R: Rng + ?Sized>(&mut self, rng: &mut R) -> Result<Vec<GameEvent>, EngineError> {
        if self.winner.is_some() {
            return Err(EngineError::TournamentFinished);
        }
        if let Some(hand) = &self.current_hand
            && !hand.is_finished()
        {
            return Err(EngineError::HandAlreadyInProgress);
        }

        let active_seats: Vec<(SeatId, u64)> = self
            .seats
            .iter()
            .filter(|s| s.stack > 0)
            .map(|s| (s.seat, s.stack))
            .collect();

        if active_seats.len() < 2 {
            return Err(EngineError::TournamentFinished);
        }

        self.hand_number += 1;

        // Rotate dealer button clockwise to the next active seat on hand 2+.
        let dealer_pos = if self.hand_number == 1 {
            0
        } else {
            let next_seat = self.next_active_seat_after(self.dealer);
            active_seats
                .iter()
                .position(|&(s, _)| s == next_seat)
                .unwrap_or(0)
        };
        self.dealer = active_seats[dealer_pos].0;

        let blinds = self.blind_schedule.forced_bets_for_hand(self.hand_number);
        let (hand, mut events) = HandState::start(
            self.hand_number,
            &self.variant,
            &active_seats,
            dealer_pos,
            blinds,
            rng,
        );

        let finished_immediately = hand.is_finished();
        self.current_hand = Some(hand);

        if finished_immediately {
            self.settle_finished_hand(&active_seats, &mut events);
        }

        Ok(events)
    }

    /// Submits `action` for `seat` in the active hand.
    pub fn apply_action(
        &mut self,
        seat: SeatId,
        action: PlayerAction,
    ) -> Result<Vec<GameEvent>, EngineError> {
        if self.winner.is_some() {
            return Err(EngineError::TournamentFinished);
        }

        let Some(hand) = self.current_hand.as_mut() else {
            return Err(EngineError::NoActiveHand);
        };
        if hand.is_finished() {
            return Err(EngineError::NoActiveHand);
        }

        let starting_stacks: Vec<(SeatId, u64)> = hand
            .seats()
            .iter()
            .map(|s| (s.seat, s.stack + s.committed_hand))
            .collect();

        let mut events = hand.apply_action(&self.variant, seat, action)?;

        if hand.is_finished() {
            self.settle_finished_hand(&starting_stacks, &mut events);
        }

        Ok(events)
    }

    /// Builds a sanitized [`PlayerView`] for `viewer` (hiding opponents' unrevealed hole cards).
    pub fn player_view(&self, viewer: SeatId) -> PlayerView {
        let hand = self.current_hand.as_ref();
        let blinds = hand.map_or_else(
            || {
                let next_hand = self.hand_number.max(1);
                self.blind_schedule.forced_bets_for_hand(next_hand)
            },
            HandState::blinds,
        );

        let hole_cards = hand
            .and_then(|h| h.seat(viewer))
            .map(|s| s.hole_cards.clone())
            .unwrap_or_default();

        let acting_seat = hand.and_then(HandState::acting_seat);
        let legal_actions = hand
            .filter(|h| !h.is_finished())
            .and_then(|h| h.legal_actions(viewer));

        let seats = self
            .seats
            .iter()
            .map(|ts| {
                if let Some(hs) = hand.and_then(|h| h.seat(ts.seat)) {
                    let stack = if hand.is_some_and(HandState::is_finished) {
                        ts.stack
                    } else {
                        hs.stack
                    };
                    let status = if ts.is_eliminated() {
                        SeatStatus::Eliminated
                    } else {
                        hs.status()
                    };
                    let revealed_cards = if hs.revealed {
                        Some(hs.hole_cards.clone())
                    } else {
                        None
                    };
                    PublicSeatView {
                        seat: ts.seat,
                        name: ts.name.clone(),
                        stack,
                        committed_this_street: hs.committed_street,
                        committed_this_hand: hs.committed_hand,
                        status,
                        finish_place: ts.finish_place,
                        revealed_cards,
                    }
                } else {
                    PublicSeatView {
                        seat: ts.seat,
                        name: ts.name.clone(),
                        stack: ts.stack,
                        committed_this_street: 0,
                        committed_this_hand: 0,
                        status: if ts.is_eliminated() {
                            SeatStatus::Eliminated
                        } else {
                            SeatStatus::Active
                        },
                        finish_place: ts.finish_place,
                        revealed_cards: None,
                    }
                }
            })
            .collect();

        PlayerView {
            viewer,
            hand_number: self.hand_number,
            street: hand.map(HandState::street),
            board: hand.map(|h| h.board().to_vec()).unwrap_or_default(),
            hole_cards,
            pots: hand.map(HandState::pots).unwrap_or_default(),
            dealer: self.dealer,
            acting_seat,
            blinds,
            legal_actions,
            seats,
            action_history: hand
                .map(|h| h.action_history().to_vec())
                .unwrap_or_default(),
        }
    }

    /// Returns the currently scheduled forced bets for the next (or active) hand.
    pub fn current_blinds(&self) -> ForcedBets {
        self.blind_schedule
            .forced_bets_for_hand(self.hand_number.max(1))
    }

    fn settle_finished_hand(
        &mut self,
        hand_starting_stacks: &[(SeatId, u64)],
        events: &mut Vec<GameEvent>,
    ) {
        let Some(hand) = &self.current_hand else {
            return;
        };

        // Sync final hand stacks back to table seats.
        let mut newly_busted: Vec<(SeatId, u64)> = Vec::new();
        for hs in hand.seats() {
            let ts = &mut self.seats[hs.seat];
            ts.stack = hs.stack;
            if ts.stack == 0 && ts.finish_place.is_none() {
                let start_stack = hand_starting_stacks
                    .iter()
                    .find(|&&(s, _)| s == hs.seat)
                    .map_or(0, |&(_, st)| st);
                newly_busted.push((hs.seat, start_stack));
            }
        }

        // Standard tournament rule: among players busted on the same hand,
        // the smaller starting stack finishes lower (eliminated first).
        newly_busted.sort_by_key(|&(seat, start_stack)| (start_stack, seat));

        let remaining_active = self.seats.iter().filter(|s| s.stack > 0).count();
        let mut next_place = remaining_active + newly_busted.len();
        for (seat, _) in newly_busted {
            self.seats[seat].finish_place = Some(next_place);
            events.push(GameEvent::PlayerEliminated {
                seat,
                finish_place: next_place,
            });
            next_place -= 1;
        }

        if remaining_active == 1
            && let Some(winner_seat) = self.seats.iter_mut().find(|s| s.stack > 0)
        {
            winner_seat.finish_place = Some(1);
            let winner = winner_seat.seat;
            self.winner = Some(winner);
            events.push(GameEvent::TournamentEnded { winner });
        }
    }

    fn next_active_seat_after(&self, seat: SeatId) -> SeatId {
        let n = self.seats.len();
        for offset in 1..=n {
            let candidate = (seat + offset) % n;
            if self.seats[candidate].stack > 0 {
                return candidate;
            }
        }
        seat
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;
    use crate::rules::{BlindLevel, ForcedBets, Street, TexasHoldem};
    use crate::state::BlindKind;

    fn make_table(names: &[&str], stack: u64, sb: u64, bb: u64) -> Table<TexasHoldem> {
        Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: names.iter().map(|s| (*s).to_string()).collect(),
            starting_stack: stack,
            blind_schedule: BlindSchedule::fixed(ForcedBets::blinds(sb, bb)),
        })
        .expect("valid table")
    }

    fn total_chips<V: Variant>(table: &Table<V>) -> u64 {
        table.seats().iter().map(|s| s.stack).sum()
    }

    #[test]
    fn rejects_invalid_table_configs() {
        assert!(Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["Solo".into()],
            starting_stack: 1000,
            blind_schedule: BlindSchedule::fixed(ForcedBets::blinds(10, 20)),
        })
        .is_err());

        assert!(Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["A".into(), "B".into()],
            starting_stack: 0,
            blind_schedule: BlindSchedule::fixed(ForcedBets::blinds(10, 20)),
        })
        .is_err());
    }

    #[test]
    fn heads_up_blinds_action_order_and_fold_win() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut table = make_table(&["Alice", "Bob"], 1000, 10, 20);

        let events = table.start_hand(&mut rng).expect("start hand");
        // Hand 1: dealer is seat 0 (Alice). In heads-up, dealer posts SB and acts first preflop.
        assert_eq!(table.dealer(), 0);
        assert_eq!(table.phase(), TablePhase::AwaitingAction(0));
        assert!(events.contains(&GameEvent::BlindPosted {
            seat: 0,
            amount: 10,
            kind: BlindKind::SmallBlind,
            is_all_in: false,
        }));
        assert!(events.contains(&GameEvent::BlindPosted {
            seat: 1,
            amount: 20,
            kind: BlindKind::BigBlind,
            is_all_in: false,
        }));

        // Alice calls 10 -> Bob (BB) gets his preflop option to check or raise.
        table.apply_action(0, PlayerAction::Call).expect("call");
        assert_eq!(table.phase(), TablePhase::AwaitingAction(1));
        let bob_legal = table.legal_actions(1).expect("bob legal");
        assert!(bob_legal.can_check);
        assert!(!bob_legal.can_fold);
        assert_eq!(bob_legal.raise_range, Some(crate::state::BetRange::new(40, 1000)));

        // Bob checks -> Flop is dealt and Bob (non-dealer) acts FIRST postflop in heads-up!
        let flop_events = table.apply_action(1, PlayerAction::Check).expect("check");
        assert!(flop_events.iter().any(|e| matches!(
            e,
            GameEvent::StreetDealt {
                street: Street::Flop,
                cards
            } if cards.len() == 3
        )));
        assert_eq!(table.phase(), TablePhase::AwaitingAction(1));

        // Bob bets 40, Alice folds -> Bob wins 40 (pot 80: 20+20+40, Bob net +20).
        table.apply_action(1, PlayerAction::Bet(40)).expect("bet");
        let fold_events = table.apply_action(0, PlayerAction::Fold).expect("fold");
        assert!(fold_events.iter().any(|e| matches!(e, GameEvent::HandEnded { hand_number: 1 })));
        assert_eq!(table.phase(), TablePhase::BetweenHands);
        assert_eq!(table.seats()[0].stack, 980);
        assert_eq!(table.seats()[1].stack, 1020);
        assert_eq!(total_chips(&table), 2000);
    }

    #[test]
    fn player_view_hides_opponent_hole_cards_until_showdown() {
        let mut rng = StdRng::seed_from_u64(7);
        let mut table = make_table(&["Alice", "Bob"], 500, 10, 20);
        table.start_hand(&mut rng).expect("start hand");

        let alice_view = table.player_view(0);
        assert_eq!(alice_view.hole_cards.len(), 2);
        assert!(alice_view.legal_actions.is_some());
        assert!(alice_view.seats[0].revealed_cards.is_none());
        assert!(alice_view.seats[1].revealed_cards.is_none());

        let bob_view = table.player_view(1);
        assert_eq!(bob_view.hole_cards.len(), 2);
        assert_ne!(alice_view.hole_cards, bob_view.hole_cards);
        assert!(bob_view.legal_actions.is_none());

        // Check/call all the way to showdown.
        table.apply_action(0, PlayerAction::Call).expect("call");
        table.apply_action(1, PlayerAction::Check).expect("check");
        for _ in 0..3 {
            table.apply_action(1, PlayerAction::Check).expect("check");
            table.apply_action(0, PlayerAction::Check).expect("check");
        }

        // At showdown, both players' cards are revealed in PlayerView.
        let post_view = table.player_view(0);
        assert_eq!(post_view.board.len(), 5);
        assert!(post_view.seats[0].revealed_cards.is_some());
        assert!(post_view.seats[1].revealed_cards.is_some());
        assert_eq!(total_chips(&table), 1000);
    }

    #[test]
    fn short_all_in_does_not_reopen_raising_for_already_acted_players() {
        let mut rng = StdRng::seed_from_u64(99);
        // 3 players: Alice (1000), Bob (1000), Carol (130).
        let mut table = Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["Alice".into(), "Bob".into(), "Carol".into()],
            starting_stack: 1000,
            blind_schedule: BlindSchedule::fixed(ForcedBets::blinds(10, 20)),
        })
        .expect("valid table");
        // Adjust Carol's stack to 130 for this scenario.
        table.seats[2].stack = 130;

        table.start_hand(&mut rng).expect("start hand");
        // Hand 1, 3 players: dealer=0 (Alice), SB=1 (Bob, 10), BB=2 (Carol, 20), UTG=0 (Alice).
        assert_eq!(table.phase(), TablePhase::AwaitingAction(0));

        // Alice raises to 100 (full raise of +80 over 20 -> min_raise_increment = 80).
        table.apply_action(0, PlayerAction::Raise(100)).expect("alice raise");
        // Bob calls 100.
        table.apply_action(1, PlayerAction::Call).expect("bob call");
        // Carol goes all-in for 130 (short raise of +30 < 80!).
        table.apply_action(2, PlayerAction::Raise(130)).expect("carol short all-in");

        // Action returns to Alice: she faces 30 more, but raising MUST NOT be re-opened!
        assert_eq!(table.phase(), TablePhase::AwaitingAction(0));
        let alice_legal = table.legal_actions(0).expect("alice legal");
        assert!(alice_legal.can_fold);
        assert_eq!(alice_legal.call_amount, Some(30));
        assert_eq!(alice_legal.raise_range, None);

        // Attempting to raise must fail with IllegalAction.
        assert!(matches!(
            table.apply_action(0, PlayerAction::Raise(210)),
            Err(EngineError::IllegalAction { .. })
        ));

        // Alice calls 30 -> Bob also cannot re-raise!
        table.apply_action(0, PlayerAction::Call).expect("alice call");
        assert_eq!(table.phase(), TablePhase::AwaitingAction(1));
        assert_eq!(table.legal_actions(1).expect("bob legal").raise_range, None);
    }

    #[test]
    fn all_in_triggers_automatic_runout_and_tournament_elimination() {
        let mut rng = StdRng::seed_from_u64(12345);
        let mut table = Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["Alice".into(), "Bob".into()],
            starting_stack: 100,
            blind_schedule: BlindSchedule::new(vec![BlindLevel {
                hands_per_level: None,
                forced_bets: ForcedBets::with_ante(10, 20, 5),
            }]),
        })
        .expect("valid table");

        // Play hands shoving all-in preflop until one player is eliminated (max 10 hands in case of chops).
        let mut tournament_ended = false;
        for _ in 0..10 {
            if matches!(table.phase(), TablePhase::Finished { .. }) {
                tournament_ended = true;
                break;
            }
            let start_events = table.start_hand(&mut rng).expect("start hand");
            if start_events
                .iter()
                .any(|e| matches!(e, GameEvent::TournamentEnded { .. }))
            {
                tournament_ended = true;
                break;
            }

            while let TablePhase::AwaitingAction(seat) = table.phase() {
                let legal = table.legal_actions(seat).expect("legal");
                let action = if let Some(r) = legal.raise_range {
                    PlayerAction::Raise(r.max)
                } else if legal.call_amount.is_some() {
                    PlayerAction::Call
                } else {
                    PlayerAction::Check
                };
                let evs = table.apply_action(seat, action).expect("apply action");
                if evs
                    .iter()
                    .any(|e| matches!(e, GameEvent::TournamentEnded { .. }))
                {
                    tournament_ended = true;
                    break;
                }
            }
            assert_eq!(total_chips(&table), 200);
        }

        assert!(tournament_ended, "heads-up all-in should finish tournament");
        let TablePhase::Finished { winner } = table.phase() else {
            panic!("expected Finished phase");
        };
        let loser = 1 - winner;
        assert_eq!(table.seats()[winner].stack, 200);
        assert_eq!(table.seats()[winner].finish_place, Some(1));
        assert_eq!(table.seats()[loser].stack, 0);
        assert_eq!(table.seats()[loser].finish_place, Some(2));
        assert!(matches!(
            table.start_hand(&mut rng),
            Err(EngineError::TournamentFinished)
        ));
    }

    #[test]
    fn multi_way_all_in_conserves_chips_and_rotates_dealer() {
        let mut rng = StdRng::seed_from_u64(2026);
        let mut table = make_table(&["P0", "P1", "P2", "P3"], 200, 10, 20);
        table.seats[1].stack = 60;
        table.seats[2].stack = 140;
        let initial_total = total_chips(&table);

        table.start_hand(&mut rng).expect("hand 1");
        assert_eq!(table.dealer(), 0);

        // Everyone shoves or calls all-in preflop.
        while let TablePhase::AwaitingAction(seat) = table.phase() {
            let legal = table.legal_actions(seat).expect("legal");
            let action = if let Some(r) = legal.raise_range {
                PlayerAction::Raise(r.max)
            } else if legal.call_amount.is_some() {
                PlayerAction::Call
            } else {
                PlayerAction::Check
            };
            table.apply_action(seat, action).expect("action");
        }

        assert_eq!(total_chips(&table), initial_total);

        // If at least 2 players remain, start hand 2 and verify dealer rotated to an active seat.
        if table.phase() == TablePhase::BetweenHands {
            table.start_hand(&mut rng).expect("hand 2");
            assert_ne!(table.dealer(), 0);
            assert!(table.seats()[table.dealer()].stack > 0);
        }
    }
}
