//! Multi-hand Sit-and-Go / tournament table state machine.

use rand::Rng;

use crate::cards::Deck;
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
        let mut deck = self.variant.build_deck();
        deck.shuffle(rng);
        self.start_hand_with_deck(deck)
    }

    /// Starts the next hand using a caller-supplied pre-shuffled [`Deck`].
    ///
    /// Rotating the dealer button and advancing blinds follow the exact same rules
    /// as [`Self::start_hand`], making this ideal for duplicate-deal simulations and
    /// deterministic edge-case tests.
    pub fn start_hand_with_deck(&mut self, deck: Deck) -> Result<Vec<GameEvent>, EngineError> {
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
        let (hand, mut events) = HandState::start_with_deck(
            self.hand_number,
            &self.variant,
            &active_seats,
            dealer_pos,
            blinds,
            deck,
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

    fn build_rigged_deck(deal_order: &[&str]) -> Deck {
        use crate::cards::Card;
        let top: Vec<Card> = deal_order
            .iter()
            .map(|s| s.parse::<Card>().expect("valid card"))
            .collect();
        let mut rest: Vec<Card> = Deck::standard_52()
            .deal_n(52)
            .expect("full deck")
            .into_iter()
            .filter(|c| !top.contains(c))
            .collect();
        // Deck::deal pops from the back, so append `top` reversed.
        for card in top.into_iter().rev() {
            rest.push(card);
        }
        Deck::from_cards(rest)
    }

    #[test]
    fn hu_short_all_in_does_not_reopen_raising_and_returns_excess() {
        let mut rng = StdRng::seed_from_u64(11);
        let mut table = make_table(&["Alice", "Bob"], 1000, 10, 20);
        table.seats[1].stack = 130;

        table.start_hand(&mut rng).expect("start");
        // Alice (BTN/SB) raises to 100 (+80 full raise -> min_raise_increment = 80).
        table.apply_action(0, PlayerAction::Raise(100)).expect("raise 100");
        // Bob (BB) shoves all-in to 130 (+30 short raise < 80).
        table.apply_action(1, PlayerAction::Raise(130)).expect("short shove");

        let alice_legal = table.legal_actions(0).expect("alice legal");
        assert!(alice_legal.can_fold);
        assert_eq!(alice_legal.call_amount, Some(30));
        assert_eq!(alice_legal.raise_range, None);
        assert!(matches!(
            table.apply_action(0, PlayerAction::Raise(210)),
            Err(EngineError::IllegalAction { .. })
        ));

        table.apply_action(0, PlayerAction::Call).expect("call");
        assert_eq!(total_chips(&table), 1130);
    }

    #[test]
    fn hu_postflop_sub_bb_all_in_keeps_bb_min_raise_increment() {
        let mut rng = StdRng::seed_from_u64(12);
        let mut table = make_table(&["Alice", "Bob"], 1000, 50, 100);
        table.seats[1].stack = 130;

        table.start_hand(&mut rng).expect("start");
        table.apply_action(0, PlayerAction::Call).expect("limp");
        table.apply_action(1, PlayerAction::Check).expect("bb check");

        // Flop: Bob acts first and bets his remaining 30 (< BB of 100).
        assert_eq!(table.phase(), TablePhase::AwaitingAction(1));
        table.apply_action(1, PlayerAction::Bet(30)).expect("sub-bb shove");

        // Bob is all-in so Alice cannot raise him (no other player can act).
        let alice_legal = table.legal_actions(0).expect("alice legal");
        assert_eq!(alice_legal.call_amount, Some(30));
        assert_eq!(alice_legal.raise_range, None);

        // Verify the same sub-BB bet rule with a 3rd active player: min raise must be 30 + BB (130).
        let mut t3 = make_table(&["A", "B", "C"], 1000, 50, 100);
        t3.seats[1].stack = 130;
        t3.start_hand(&mut rng).expect("start 3p");
        t3.apply_action(0, PlayerAction::Call).expect("a call");
        t3.apply_action(1, PlayerAction::Call).expect("b call");
        t3.apply_action(2, PlayerAction::Check).expect("c check");
        t3.apply_action(1, PlayerAction::Bet(30)).expect("b sub-bb shove");
        let c_legal = t3.legal_actions(2).expect("c legal");
        assert_eq!(c_legal.raise_range, Some(crate::state::BetRange::new(130, 900)));
        assert!(matches!(
            t3.apply_action(2, PlayerAction::Raise(60)),
            Err(EngineError::IllegalAction { .. })
        ));
    }

    #[test]
    fn hu_min_raise_rules_open_reraise_bb_option_and_clamp() {
        let mut rng = StdRng::seed_from_u64(13);
        let mut table = make_table(&["Alice", "Bob"], 1000, 50, 100);

        table.start_hand(&mut rng).expect("hand 1");
        let open_legal = table.legal_actions(0).expect("open legal");
        assert_eq!(open_legal.raise_range, Some(crate::state::BetRange::new(200, 1000)));
        assert!(matches!(
            table.apply_action(0, PlayerAction::Raise(150)),
            Err(EngineError::IllegalAction { .. })
        ));

        // Open to 250 (+150 increment) -> Bob's min 3-bet is 250 + 150 = 400.
        table.apply_action(0, PlayerAction::Raise(250)).expect("open 250");
        let reraise_legal = table.legal_actions(1).expect("reraise legal");
        assert_eq!(reraise_legal.raise_range, Some(crate::state::BetRange::new(400, 1000)));
        assert!(matches!(
            table.apply_action(1, PlayerAction::Raise(350)),
            Err(EngineError::IllegalAction { .. })
        ));
        table.apply_action(1, PlayerAction::Fold).expect("fold");

        // Hand 2: dealer rotates to Bob (seat 1). Bob limps -> Alice (BB) gets check/min-raise option.
        table.start_hand(&mut rng).expect("hand 2");
        assert_eq!(table.dealer(), 1);
        table.apply_action(1, PlayerAction::Call).expect("limp");
        let bb_legal = table.legal_actions(0).expect("bb option");
        assert!(bb_legal.can_check);
        assert!(!bb_legal.can_fold);
        assert_eq!(bb_legal.raise_range, Some(crate::state::BetRange::new(200, 1100)));

        // Postflop min-bet is 1 BB (100).
        table.apply_action(0, PlayerAction::Check).expect("bb check");
        let flop_legal = table.legal_actions(0).expect("flop legal");
        assert_eq!(flop_legal.bet_range, Some(crate::state::BetRange::new(100, 1000)));
        assert!(matches!(
            table.apply_action(0, PlayerAction::Bet(50)),
            Err(EngineError::IllegalAction { .. })
        ));

        // Clamped short raise: Bob has 220 total remaining against raise to 200 (min_full = 300 > 220).
        let mut clamp_t = make_table(&["Alice", "Bob"], 1000, 50, 100);
        clamp_t.seats[1].stack = 220;
        clamp_t.start_hand(&mut rng).expect("clamp start");
        clamp_t.apply_action(0, PlayerAction::Raise(200)).expect("open 200");
        let clamped_legal = clamp_t.legal_actions(1).expect("clamped legal");
        assert_eq!(clamped_legal.raise_range, Some(crate::state::BetRange::new(220, 220)));
    }

    #[test]
    fn hu_split_pot_and_short_all_in_excess_conserve_chips() {
        // Board is a Royal Flush in hearts so both players always chop.
        let deck = build_rigged_deck(&[
            "2c", "3d", // Bob (BB, dealt first)
            "4c", "5d", // Alice (SB/BTN, dealt second)
            "Th", "Jh", "Qh", "Kh", "Ah",
        ]);
        let mut table = make_table(&["Alice", "Bob"], 1000, 50, 100);
        table.seats[1].stack = 130;

        table.start_hand_with_deck(deck).expect("rigged start");
        table.apply_action(0, PlayerAction::Raise(400)).expect("alice raise 400");
        table.apply_action(1, PlayerAction::Call).expect("bob call all-in 130");

        // Bob gets half of 260 main pot (130); Alice gets half (130) + uncalled excess (270) = 1000.
        assert_eq!(table.seats()[0].stack, 1000);
        assert_eq!(table.seats()[1].stack, 130);
        assert_eq!(total_chips(&table), 1130);
    }

    #[test]
    fn three_player_odd_chip_split_awards_clockwise_from_button() {
        // Seat 0 = BTN, Seat 1 = SB (posts 15 and folds -> odd dead money!), Seat 2 = BB (30).
        let deck = build_rigged_deck(&[
            "2c", "3d", // Seat 1 (SB)
            "4c", "5d", // Seat 2 (BB)
            "6c", "7d", // Seat 0 (BTN)
            "Th", "Jh", "Qh", "Kh", "Ah",
        ]);
        let mut table = make_table(&["BTN", "SB", "BB"], 500, 15, 30);
        table.start_hand_with_deck(deck).expect("start");
        table.apply_action(0, PlayerAction::Call).expect("btn call 30");
        table.apply_action(1, PlayerAction::Fold).expect("sb fold leaving 15");
        table.apply_action(2, PlayerAction::Check).expect("bb check");
        for _ in 0..3 {
            table.apply_action(2, PlayerAction::Check).expect("bb check");
            table.apply_action(0, PlayerAction::Check).expect("btn check");
        }

        // Pot = 30 + 15 + 30 = 75 -> split between Seat 2 and Seat 0: Seat 2 is earlier clockwise
        // from left of BTN (seat 0), so Seat 2 gets 38 (+8 net) and Seat 0 gets 37 (+7 net).
        assert_eq!(table.seats()[2].stack, 508);
        assert_eq!(table.seats()[0].stack, 507);
        assert_eq!(table.seats()[1].stack, 485);
        assert_eq!(total_chips(&table), 1500);
    }

    #[test]
    fn hu_stack_smaller_than_big_blind_variants() {
        let mut rng = StdRng::seed_from_u64(42);

        // 1. SB stack < BB (15 vs 10/20): SB posts 10 (5 left), can only call 5 or fold.
        let mut t1 = make_table(&["SB", "BB"], 1000, 10, 20);
        t1.seats[0].stack = 15;
        t1.start_hand(&mut rng).expect("t1 start");
        let l1 = t1.legal_actions(0).expect("sb legal");
        assert_eq!(l1.call_amount, Some(5));
        assert_eq!(l1.raise_range, None);
        t1.apply_action(0, PlayerAction::Call).expect("sb calls all-in");
        assert_eq!(total_chips(&t1), 1015);

        // 2. BB stack between SB and BB (12 vs 10/20): SB must call 2 or fold, cannot raise.
        let mut t2 = make_table(&["SB", "BB"], 1000, 10, 20);
        t2.seats[1].stack = 12;
        t2.start_hand(&mut rng).expect("t2 start");
        let l2 = t2.legal_actions(0).expect("sb legal");
        assert_eq!(l2.call_amount, Some(2));
        assert_eq!(l2.raise_range, None);
        t2.apply_action(0, PlayerAction::Call).expect("sb calls 2");
        assert_eq!(total_chips(&t2), 1012);

        // 3. BB stack <= SB (5 vs 10/20): immediate runout & uncalled excess returned.
        let mut t3 = make_table(&["SB", "BB"], 1000, 10, 20);
        t3.seats[1].stack = 5;
        let evs = t3.start_hand(&mut rng).expect("t3 start");
        assert!(evs.iter().any(|e| matches!(e, GameEvent::HandEnded { hand_number: 1 })));
        assert_eq!(total_chips(&t3), 1005);

        // 4a. Both stacks < BB (SB=12, BB=15 vs 10/20): SB still has 2 left to call or fold.
        let mut t4a = make_table(&["SB", "BB"], 15, 10, 20);
        t4a.seats[0].stack = 12;
        t4a.start_hand(&mut rng).expect("t4a start");
        let l4a = t4a.legal_actions(0).expect("sb legal with 2 left");
        assert_eq!(l4a.call_amount, Some(2));
        assert_eq!(l4a.raise_range, None);
        t4a.apply_action(0, PlayerAction::Call).expect("sb calls final 2");
        assert_eq!(total_chips(&t4a), 27);

        // 4b. SB <= SB blind and BB < BB blind (SB=9, BB=15 vs 10/20): immediate runout on start_hand.
        let mut t4b = make_table(&["SB", "BB"], 15, 10, 20);
        t4b.seats[0].stack = 9;
        let evs4b = t4b.start_hand(&mut rng).expect("t4b start");
        assert!(evs4b.iter().any(|e| matches!(e, GameEvent::HandEnded { hand_number: 1 })));
        assert_eq!(total_chips(&t4b), 24);

        // 5a. Short stack < ante + BB (BB=12 with blinds 10/20, ante 5): ante (5) + BB (7 all-in).
        // Because BB's street bet (7) <= SB (10), hand runs out immediately; check BlindPosted event.
        let mut t5 = Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["SB".into(), "BB".into()],
            starting_stack: 1000,
            blind_schedule: BlindSchedule::fixed(ForcedBets::with_ante(10, 20, 5)),
        })
        .expect("t5 table");
        t5.seats[1].stack = 12;
        let evs5 = t5.start_hand(&mut rng).expect("t5 start");
        assert!(evs5.contains(&GameEvent::BlindPosted {
            seat: 1,
            amount: 5,
            kind: BlindKind::Ante,
            is_all_in: false,
        }));
        assert!(evs5.contains(&GameEvent::BlindPosted {
            seat: 1,
            amount: 7,
            kind: BlindKind::BigBlind,
            is_all_in: true,
        }));
        assert_eq!(total_chips(&t5), 1012);

        // 5b. BB=18 with blinds 10/20, ante 5: posts 5 ante + 13 BB (hand stays preflop -> committed_this_street == 13).
        let mut t5b = Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["SB".into(), "BB".into()],
            starting_stack: 1000,
            blind_schedule: BlindSchedule::fixed(ForcedBets::with_ante(10, 20, 5)),
        })
        .expect("t5b table");
        t5b.seats[1].stack = 18;
        t5b.start_hand(&mut rng).expect("t5b start");
        let bb_view = t5b.player_view(1);
        assert_eq!(bb_view.seats[1].committed_this_hand, 18);
        assert_eq!(bb_view.seats[1].committed_this_street, 13);
        assert_eq!(t5b.legal_actions(0).expect("sb legal").call_amount, Some(3));
        assert_eq!(total_chips(&t5b), 1018);
    }

    #[test]
    fn duplicate_deck_replays_identical_hole_cards_and_board_across_swapped_seats() {
        let mut deck_rng = StdRng::seed_from_u64(777);
        let mut deck = TexasHoldem::no_limit().build_deck();
        deck.shuffle(&mut deck_rng);

        let mut ta = make_table(&["A", "B"], 1000, 50, 100);
        ta.start_hand_with_deck(deck.clone()).expect("ta");
        let a_hole_0 = ta.player_view(0).hole_cards;
        let a_hole_1 = ta.player_view(1).hole_cards;

        let mut tb = make_table(&["B", "A"], 1000, 50, 100);
        tb.start_hand_with_deck(deck).expect("tb");
        assert_eq!(tb.player_view(0).hole_cards, a_hole_0);
        assert_eq!(tb.player_view(1).hole_cards, a_hole_1);
    }
}
