//! Single-hand poker state machine (blinds, dealing, betting rounds, runouts, and showdown).

use rand::Rng;

use crate::cards::{Card, Deck};
use crate::eval::HandRank;
use crate::rules::{ForcedBets, Street, Variant};
use crate::state::SeatId;
use crate::state::action::{BetRange, EngineError, LegalActions, PlayerAction};
use crate::state::event::{BlindKind, GameEvent};
use crate::state::pot::{Pot, SeatContribution, build_pots, resolve_pots};
use crate::state::view::{ActionRecord, SeatStatus};

/// Per-seat state within a single hand.
#[derive(Debug, Clone)]
pub struct HandSeat {
    pub seat: SeatId,
    pub stack: u64,
    pub hole_cards: Vec<Card>,
    pub committed_street: u64,
    pub committed_hand: u64,
    pub folded: bool,
    pub all_in: bool,
    pub revealed: bool,
    acted_this_street: bool,
    last_acted_raise_seq: Option<u32>,
}

impl HandSeat {
    fn new(seat: SeatId, stack: u64) -> Self {
        Self {
            seat,
            stack,
            hole_cards: Vec::new(),
            committed_street: 0,
            committed_hand: 0,
            folded: false,
            all_in: stack == 0,
            revealed: false,
            acted_this_street: false,
            last_acted_raise_seq: None,
        }
    }

    pub fn status(&self) -> SeatStatus {
        if self.folded {
            SeatStatus::Folded
        } else if self.all_in {
            SeatStatus::AllIn
        } else {
            SeatStatus::Active
        }
    }

    fn commit(&mut self, amount: u64, counts_toward_street: bool) -> u64 {
        let actual = amount.min(self.stack);
        self.stack -= actual;
        self.committed_hand += actual;
        if counts_toward_street {
            self.committed_street += actual;
        }
        if self.stack == 0 {
            self.all_in = true;
        }
        actual
    }
}

/// Self-contained state machine for a single community-card poker hand.
#[derive(Debug, Clone)]
pub struct HandState {
    hand_number: u64,
    deck: Deck,
    street: Street,
    board: Vec<Card>,
    seats: Vec<HandSeat>,
    dealer_pos: usize,
    blinds: ForcedBets,
    current_bet: u64,
    min_raise_increment: u64,
    full_raise_seq: u32,
    acting_pos: Option<usize>,
    finished: bool,
    action_history: Vec<ActionRecord>,
}

impl HandState {
    /// Starts a new hand with the given active `(SeatId, stack)` participants in clockwise order.
    ///
    /// `dealer_pos` is the index within `participants` holding the dealer button.
    pub fn start<V: Variant, R: Rng + ?Sized>(
        hand_number: u64,
        variant: &V,
        participants: &[(SeatId, u64)],
        dealer_pos: usize,
        blinds: ForcedBets,
        rng: &mut R,
    ) -> (Self, Vec<GameEvent>) {
        let mut deck = variant.build_deck();
        deck.shuffle(rng);
        Self::start_with_deck(hand_number, variant, participants, dealer_pos, blinds, deck)
    }

    /// Starts a new hand using a caller-supplied pre-shuffled [`Deck`].
    ///
    /// Useful for duplicate deals (replaying identical card sequences across swapped seats)
    /// and deterministic edge-case unit tests.
    pub fn start_with_deck<V: Variant>(
        hand_number: u64,
        variant: &V,
        participants: &[(SeatId, u64)],
        dealer_pos: usize,
        blinds: ForcedBets,
        deck: Deck,
    ) -> (Self, Vec<GameEvent>) {
        assert!(
            participants.len() >= 2,
            "a poker hand requires at least 2 participants"
        );
        assert!(
            dealer_pos < participants.len(),
            "dealer_pos out of bounds"
        );

        let seats: Vec<HandSeat> = participants
            .iter()
            .map(|&(seat, stack)| HandSeat::new(seat, stack))
            .collect();

        let dealer_seat = seats[dealer_pos].seat;
        let mut events = vec![GameEvent::HandStarted {
            hand_number,
            dealer: dealer_seat,
            blinds,
        }];

        let mut hand = Self {
            hand_number,
            deck,
            street: Street::Preflop,
            board: Vec::with_capacity(5),
            seats,
            dealer_pos,
            blinds,
            current_bet: 0,
            min_raise_increment: blinds.big_blind.max(1),
            full_raise_seq: 0,
            acting_pos: None,
            finished: false,
            action_history: Vec::new(),
        };

        // 1. Post antes (antes add to the pot but do NOT count toward committed_street).
        if blinds.ante > 0 {
            for idx in hand.clockwise_indices_from_left_of_button() {
                let actual = hand.seats[idx].commit(blinds.ante, false);
                if actual > 0 {
                    events.push(GameEvent::BlindPosted {
                        seat: hand.seats[idx].seat,
                        amount: actual,
                        kind: BlindKind::Ante,
                        is_all_in: hand.seats[idx].all_in,
                    });
                }
            }
        }

        // 2. Post Small Blind and Big Blind (heads-up: dealer is Small Blind).
        let (sb_pos, bb_pos, first_preflop_pos) = if hand.seats.len() == 2 {
            let sb = dealer_pos;
            let bb = (dealer_pos + 1) % 2;
            (sb, bb, sb)
        } else {
            let n = hand.seats.len();
            let sb = (dealer_pos + 1) % n;
            let bb = (dealer_pos + 2) % n;
            let utg = (dealer_pos + 3) % n;
            (sb, bb, utg)
        };

        if blinds.small_blind > 0 {
            let actual = hand.seats[sb_pos].commit(blinds.small_blind, true);
            if actual > 0 {
                hand.current_bet = hand.current_bet.max(hand.seats[sb_pos].committed_street);
                events.push(GameEvent::BlindPosted {
                    seat: hand.seats[sb_pos].seat,
                    amount: actual,
                    kind: BlindKind::SmallBlind,
                    is_all_in: hand.seats[sb_pos].all_in,
                });
            }
        }

        if blinds.big_blind > 0 {
            let actual = hand.seats[bb_pos].commit(blinds.big_blind, true);
            if actual > 0 {
                hand.current_bet = hand.current_bet.max(hand.seats[bb_pos].committed_street);
                events.push(GameEvent::BlindPosted {
                    seat: hand.seats[bb_pos].seat,
                    amount: actual,
                    kind: BlindKind::BigBlind,
                    is_all_in: hand.seats[bb_pos].all_in,
                });
            }
        }

        // 3. Deal private hole cards clockwise from left of the dealer button.
        let hole_count = variant.hole_card_count();
        for idx in hand.clockwise_indices_from_left_of_button() {
            let cards = hand
                .deck
                .deal_n(hole_count)
                .expect("deck must contain enough cards for all players");
            hand.seats[idx].hole_cards = cards;
            events.push(GameEvent::HoleCardsDealt {
                seat: hand.seats[idx].seat,
                count: hole_count,
            });
        }

        // 4. Determine first actor (or run out directly if everyone is already all-in from blinds).
        hand.advance_or_select_actor(variant, first_preflop_pos, &mut events);

        (hand, events)
    }

    pub fn hand_number(&self) -> u64 {
        self.hand_number
    }

    pub fn street(&self) -> Street {
        self.street
    }

    pub fn board(&self) -> &[Card] {
        &self.board
    }

    pub fn blinds(&self) -> ForcedBets {
        self.blinds
    }

    pub fn dealer_seat(&self) -> SeatId {
        self.seats[self.dealer_pos].seat
    }

    pub fn acting_seat(&self) -> Option<SeatId> {
        self.acting_pos.map(|idx| self.seats[idx].seat)
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn seats(&self) -> &[HandSeat] {
        &self.seats
    }

    pub fn seat(&self, seat_id: SeatId) -> Option<&HandSeat> {
        self.seats.iter().find(|s| s.seat == seat_id)
    }

    pub fn action_history(&self) -> &[ActionRecord] {
        &self.action_history
    }

    /// Computes the current main and side pots from all seat contributions so far.
    pub fn pots(&self) -> Vec<Pot> {
        let contributions: Vec<SeatContribution> = self
            .seats
            .iter()
            .map(|s| SeatContribution {
                seat: s.seat,
                committed: s.committed_hand,
                folded: s.folded,
            })
            .collect();
        build_pots(&contributions)
    }

    /// Returns the legal actions for `seat_id` if it is currently their turn.
    pub fn legal_actions(&self, seat_id: SeatId) -> Option<LegalActions> {
        let pos = self.acting_pos?;
        let seat = &self.seats[pos];
        if seat.seat != seat_id {
            return None;
        }

        let to_call = self.current_bet.saturating_sub(seat.committed_street);
        let other_can_act = self
            .seats
            .iter()
            .enumerate()
            .any(|(i, s)| i != pos && !s.folded && !s.all_in);

        if self.current_bet == 0 {
            let bet_range = if seat.stack > 0 && other_can_act {
                let min_bet = self.blinds.big_blind.max(1).min(seat.stack);
                Some(BetRange::new(min_bet, seat.stack))
            } else {
                None
            };

            Some(LegalActions {
                can_fold: false,
                can_check: true,
                call_amount: None,
                bet_range,
                raise_range: None,
            })
        } else {
            let can_check = to_call == 0;
            let can_fold = to_call > 0;
            let call_amount = if to_call > 0 {
                Some(to_call.min(seat.stack))
            } else {
                None
            };

            let max_total = seat.committed_street + seat.stack;
            let raising_open = seat.last_acted_raise_seq != Some(self.full_raise_seq);
            let raise_range = if raising_open && other_can_act && max_total > self.current_bet {
                let min_full = self.current_bet + self.min_raise_increment.max(1);
                let min_total = min_full.min(max_total);
                Some(BetRange::new(min_total, max_total))
            } else {
                None
            };

            Some(LegalActions {
                can_fold,
                can_check,
                call_amount,
                bet_range: None,
                raise_range,
            })
        }
    }

    /// Applies `action` for `seat_id`, advancing streets/showdown as needed.
    pub fn apply_action<V: Variant>(
        &mut self,
        variant: &V,
        seat_id: SeatId,
        action: PlayerAction,
    ) -> Result<Vec<GameEvent>, EngineError> {
        let Some(pos) = self.acting_pos else {
            return Err(EngineError::NoActiveHand);
        };
        let expected = self.seats[pos].seat;
        if expected != seat_id {
            return Err(EngineError::NotYourTurn {
                expected,
                got: seat_id,
            });
        }

        let legal = self
            .legal_actions(seat_id)
            .ok_or(EngineError::NoActiveHand)?;
        legal.validate(action)?;

        let mut events = Vec::new();
        let chips_committed = match action {
            PlayerAction::Fold => {
                self.seats[pos].folded = true;
                self.seats[pos].acted_this_street = true;
                self.seats[pos].last_acted_raise_seq = Some(self.full_raise_seq);
                0
            }
            PlayerAction::Check => {
                self.seats[pos].acted_this_street = true;
                self.seats[pos].last_acted_raise_seq = Some(self.full_raise_seq);
                0
            }
            PlayerAction::Call => {
                let to_call = self
                    .current_bet
                    .saturating_sub(self.seats[pos].committed_street);
                let paid = self.seats[pos].commit(to_call, true);
                self.seats[pos].acted_this_street = true;
                self.seats[pos].last_acted_raise_seq = Some(self.full_raise_seq);
                paid
            }
            PlayerAction::Bet(amount) => {
                let paid = self.seats[pos].commit(amount, true);
                self.current_bet = self.seats[pos].committed_street;
                if paid >= self.min_raise_increment {
                    self.min_raise_increment = paid;
                    self.full_raise_seq += 1;
                }
                self.seats[pos].acted_this_street = true;
                self.seats[pos].last_acted_raise_seq = Some(self.full_raise_seq);
                paid
            }
            PlayerAction::Raise(to_amount) => {
                let needed = to_amount - self.seats[pos].committed_street;
                let paid = self.seats[pos].commit(needed, true);
                let new_total = self.seats[pos].committed_street;
                let raise_delta = new_total.saturating_sub(self.current_bet);
                if raise_delta >= self.min_raise_increment {
                    self.min_raise_increment = raise_delta;
                    self.full_raise_seq += 1;
                }
                self.current_bet = new_total;
                self.seats[pos].acted_this_street = true;
                self.seats[pos].last_acted_raise_seq = Some(self.full_raise_seq);
                paid
            }
        };

        let is_all_in = self.seats[pos].all_in;
        self.action_history.push(ActionRecord {
            street: self.street,
            seat: seat_id,
            action,
            chips_committed,
        });
        events.push(GameEvent::ActionTaken {
            seat: seat_id,
            action,
            chips_committed,
            is_all_in,
        });

        let next_start = (pos + 1) % self.seats.len();
        self.advance_or_select_actor(variant, next_start, &mut events);
        Ok(events)
    }

    fn advance_or_select_actor<V: Variant>(
        &mut self,
        variant: &V,
        start_pos: usize,
        events: &mut Vec<GameEvent>,
    ) {
        // If only one non-folded player remains, award pots immediately without showdown.
        let non_folded: Vec<usize> = self
            .seats
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.folded)
            .map(|(i, _)| i)
            .collect();

        if non_folded.len() <= 1 {
            self.finish_hand(variant, false, events);
            return;
        }

        // Check if anyone still needs to act on the current street.
        let can_act_count = self
            .seats
            .iter()
            .filter(|s| !s.folded && !s.all_in)
            .count();
        let needs_call_count = self
            .seats
            .iter()
            .filter(|s| !s.folded && !s.all_in && s.committed_street < self.current_bet)
            .count();

        let street_done = can_act_count == 0
            || (can_act_count == 1 && needs_call_count == 0)
            || self.find_next_actor(start_pos).is_none();

        if !street_done {
            self.acting_pos = self.find_next_actor(start_pos);
            return;
        }

        // Current betting round is complete: advance to next street or showdown.
        loop {
            match self.street.next() {
                Some(next_street) => {
                    self.street = next_street;
                    let deal_count = variant.board_cards_for_street(next_street);
                    let dealt = self
                        .deck
                        .deal_n(deal_count)
                        .expect("deck must contain enough cards for board");
                    self.board.extend_from_slice(&dealt);
                    events.push(GameEvent::StreetDealt {
                        street: next_street,
                        cards: dealt,
                    });

                    // Reset street betting state.
                    self.current_bet = 0;
                    self.min_raise_increment = self.blinds.big_blind.max(1);
                    self.full_raise_seq = 0;
                    for s in &mut self.seats {
                        s.committed_street = 0;
                        s.acted_this_street = false;
                        s.last_acted_raise_seq = None;
                    }

                    // If at least 2 players can still bet, start action left of the dealer button.
                    let active_betting = self
                        .seats
                        .iter()
                        .filter(|s| !s.folded && !s.all_in)
                        .count();
                    if active_betting >= 2 {
                        let postflop_start = (self.dealer_pos + 1) % self.seats.len();
                        self.acting_pos = self.find_next_actor(postflop_start);
                        return;
                    }
                    // Otherwise everyone (or all but one) is all-in: continue runout.
                }
                None => {
                    self.finish_hand(variant, true, events);
                    return;
                }
            }
        }
    }

    fn find_next_actor(&self, start_pos: usize) -> Option<usize> {
        let n = self.seats.len();
        for offset in 0..n {
            let idx = (start_pos + offset) % n;
            let s = &self.seats[idx];
            if !s.folded && !s.all_in && (!s.acted_this_street || s.committed_street < self.current_bet)
            {
                return Some(idx);
            }
        }
        None
    }

    fn finish_hand<V: Variant>(
        &mut self,
        variant: &V,
        showdown: bool,
        events: &mut Vec<GameEvent>,
    ) {
        self.acting_pos = None;
        self.finished = true;

        let pots = self.pots();
        let mut hand_ranks: Vec<(SeatId, HandRank)> = Vec::new();

        if showdown {
            for idx in self.clockwise_indices_from_left_of_button() {
                if !self.seats[idx].folded {
                    let evaluated = variant
                        .evaluate_best_hand(&self.seats[idx].hole_cards, &self.board)
                        .expect("showdown hand must be evaluable");
                    self.seats[idx].revealed = true;
                    hand_ranks.push((self.seats[idx].seat, evaluated.rank));
                    events.push(GameEvent::ShowdownRevealed {
                        seat: self.seats[idx].seat,
                        hole_cards: self.seats[idx].hole_cards.clone(),
                        hand_rank: evaluated.rank,
                        best_five: evaluated.best_five,
                    });
                }
            }
        }

        let order_from_left: Vec<SeatId> = self
            .clockwise_indices_from_left_of_button()
            .into_iter()
            .map(|i| self.seats[i].seat)
            .collect();

        let payouts = resolve_pots(&pots, &hand_ranks, &order_from_left);
        for payout in payouts {
            for &(winner_seat, amount) in &payout.awards {
                if let Some(s) = self.seats.iter_mut().find(|s| s.seat == winner_seat) {
                    s.stack += amount;
                }
            }
            events.push(GameEvent::PotAwarded {
                pot_index: payout.pot_index,
                amount: payout.amount,
                awards: payout.awards,
            });
        }

        events.push(GameEvent::HandEnded {
            hand_number: self.hand_number,
        });
    }

    fn clockwise_indices_from_left_of_button(&self) -> Vec<usize> {
        let n = self.seats.len();
        (1..=n).map(|offset| (self.dealer_pos + offset) % n).collect()
    }
}
