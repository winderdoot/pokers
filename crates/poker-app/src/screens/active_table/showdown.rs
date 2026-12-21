use poker_engine::{Card, EvaluatedHand, HandCategory, HandRank};
use slint::SharedString;

use crate::animations::easing;
use crate::animations::timeline::{Stage, StageTimeline};
use crate::audio::SoundCue;
use crate::models::card::{card_to_slint_highlighted, empty_card_slot};
use crate::models::options::PayoutPacing;
use crate::models::seat::seat_orbit;
use crate::screens::active_table::payouts::{PotDescriptor, PotKind};
use crate::{FlyingChipData, PotData, ShowdownHandData};

const PRESENT_CARDS_SECS: f32 = 0.65;
const REVEAL_SEAT_SECS: f32 = 2.50;
const WINNER_SPOTLIGHT_SECS: f32 = 2.50;
const AWARD_POT_SECS: f32 = 1.50;

/// RPG-style rarity tier communicating poker hand strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RarityTier {
    Common = 0,    // High Card (Silver/White)
    Uncommon = 1,  // One Pair (Green)
    Rare = 2,      // Two Pair, Three of a Kind (Blue)
    Epic = 3,      // Straight, Flush (Purple)
    Legendary = 4, // Full House, Four of a Kind (Orange)
    Mythic = 5,    // Straight Flush, Royal Flush (Radiant Gold)
}

impl RarityTier {
    pub fn from_hand_rank(rank: HandRank) -> Self {
        match rank.category() {
            HandCategory::HighCard => Self::Common,
            HandCategory::OnePair => Self::Uncommon,
            HandCategory::TwoPair | HandCategory::ThreeOfAKind => Self::Rare,
            HandCategory::Straight | HandCategory::Flush => Self::Epic,
            HandCategory::FullHouse | HandCategory::FourOfAKind => Self::Legendary,
            HandCategory::StraightFlush => Self::Mythic,
        }
    }

    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// One participant's showdown hand, evaluated rank, and separated primary vs. kicker highlights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowdownEntry {
    pub seat: usize,
    pub hole_cards: Vec<Card>,
    pub hand_rank: HandRank,
    pub evaluated: EvaluatedHand,
    pub board_snapshot: Vec<Card>,
    pub hand_label: String,
    pub rarity: RarityTier,
    /// Board card highlight kind per index (`0` = none, `1` = primary made hand, `2` = kicker).
    pub board_highlight_kinds: [i32; 5],
    /// Hole card highlight kind per slot (`0` = none, `1` = primary made hand, `2` = kicker).
    pub hole_highlight_kinds: [i32; 2],
    pub is_best_hand_winner: bool,
}

impl ShowdownEntry {
    pub fn new(
        seat: usize,
        hole_cards: Vec<Card>,
        hand_rank: HandRank,
        best_five: [Card; 5],
        board: &[Card],
    ) -> Self {
        let evaluated = EvaluatedHand {
            rank: hand_rank,
            best_five,
        };
        let mut entry = Self {
            seat,
            hole_cards,
            hand_rank,
            evaluated,
            board_snapshot: board.to_vec(),
            hand_label: hand_rank.to_string(),
            rarity: RarityTier::from_hand_rank(hand_rank),
            board_highlight_kinds: [0; 5],
            hole_highlight_kinds: [0; 2],
            is_best_hand_winner: false,
        };
        entry.recompute_highlights(&[]);
        entry
    }

    /// Recomputes `board_highlight_kinds` and `hole_highlight_kinds` using
    /// `EvaluatedHand::relevant_cards(opponents)` so only the core made hand (`1`)
    /// and meaningful tiebreaker kicker(s) (`2`) are highlighted.
    pub fn recompute_highlights(&mut self, opponents: &[EvaluatedHand]) {
        let breakdown = self.evaluated.relevant_cards(opponents);
        let mut board_kinds = [0i32; 5];
        for (i, card) in self.board_snapshot.iter().enumerate().take(5) {
            if breakdown.primary.contains(card) {
                board_kinds[i] = 1;
            } else if breakdown.kickers.contains(card) {
                board_kinds[i] = 2;
            }
        }
        let mut hole_kinds = [0i32; 2];
        for (i, card) in self.hole_cards.iter().enumerate().take(2) {
            if breakdown.primary.contains(card) {
                hole_kinds[i] = 1;
            } else if breakdown.kickers.contains(card) {
                hole_kinds[i] = 2;
            }
        }
        self.board_highlight_kinds = board_kinds;
        self.hole_highlight_kinds = hole_kinds;
    }
}

/// Discrete stage in the end-of-hand showdown + payout timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionStage {
    /// Grow participating hole cards and slide them onto the table felt.
    PresentCards,
    /// Prompt the user to click anywhere to reveal `entry_index`'s hand (or start reveals).
    WaitRevealPrompt { entry_index: usize },
    /// Flip `entry_index`'s cards, show RPG rarity badge, and highlight used board cards.
    RevealSeat { entry_index: usize },
    /// Prompt the user to click anywhere to announce the best-hand winner (StepByStep mode).
    WaitSpotlightPrompt,
    /// Flashy celebration announcing the strongest hand winner(s).
    WinnerSpotlight,
    /// Prompt the user to click to distribute pots (or the next pot in StepByStep mode).
    WaitPayoutPrompt { pot_step_index: usize },
    /// Fly chip packets from `pot_step_index` to its winner(s).
    AwardPot { pot_step_index: usize },
}

/// Identifies which single lightweight UI property needs per-frame 60 FPS updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveFrameKind {
    Static,
    PresentCards,
    WinnerSpotlight,
    AwardPot,
}

/// Top-of-table stage title and click-to-advance prompt state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StageBannerState {
    pub title: String,
    pub prompt: String,
    pub clickable: bool,
    pub waiting_for_click: bool,
}

/// Flashy winner spotlight state rendered during `ResolutionStage::WinnerSpotlight`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WinnerSpotlightState {
    pub visible: bool,
    pub title: String,
    pub hand_label: String,
    pub rarity_tier: i32,
    pub pulse: f32,
}

/// Orchestrates the entire end-of-hand showdown reveal, winner spotlight, and pot distribution.
#[derive(Debug, Default, Clone)]
pub struct HandResolutionSequencer {
    timeline: StageTimeline<ResolutionStage>,
    showdown_entries: Vec<ShowdownEntry>,
    pot_steps: Vec<PotDescriptor>,
    last_sound_stage: Option<usize>,
    reveal_sound_stage: Option<usize>,
    land_sound_stage: Option<usize>,
    pending_sounds: Vec<SoundCue>,
}

impl HandResolutionSequencer {
    pub fn clear(&mut self) {
        self.timeline.clear();
        self.showdown_entries.clear();
        self.pot_steps.clear();
        self.last_sound_stage = None;
        self.reveal_sound_stage = None;
        self.land_sound_stage = None;
        self.pending_sounds.clear();
    }

    pub fn drain_sounds(&mut self) -> Vec<SoundCue> {
        std::mem::take(&mut self.pending_sounds)
    }

    fn emit_stage_sounds(&mut self) {
        let Some((&stage, progress)) = self.timeline.current() else {
            return;
        };
        let stage_idx = self.timeline.stage_index();

        if self.last_sound_stage != Some(stage_idx) {
            self.last_sound_stage = Some(stage_idx);
            match stage {
                ResolutionStage::PresentCards => {
                    self.pending_sounds.push(SoundCue::ShowdownPresent);
                }
                ResolutionStage::RevealSeat { .. } => {
                    // Fire the card flip snap immediately as `face_up` flips to `true` (t = 0.0).
                    self.pending_sounds.push(SoundCue::CardFlip);
                }
                ResolutionStage::WinnerSpotlight => {
                    self.pending_sounds.push(SoundCue::WinnerSpotlight);
                }
                ResolutionStage::AwardPot { .. } => {
                    self.pending_sounds.push(SoundCue::PotAwardLaunch);
                }
                _ => {}
            }
        }

        match stage {
            ResolutionStage::RevealSeat { entry_index }
                if progress >= 0.14 && self.reveal_sound_stage != Some(stage_idx) =>
            {
                self.reveal_sound_stage = Some(stage_idx);
                let rarity = self
                    .showdown_entries
                    .get(entry_index)
                    .map_or(0, |e| e.rarity.as_i32());
                self.pending_sounds
                    .push(SoundCue::showdown_reveal_for_rarity(rarity));
            }
            ResolutionStage::AwardPot { .. }
                if progress >= 0.72 && self.land_sound_stage != Some(stage_idx) =>
            {
                self.land_sound_stage = Some(stage_idx);
                self.pending_sounds.push(SoundCue::PotAwardLand);
            }
            _ => {}
        }
    }

    pub fn start(
        &mut self,
        mut showdown_entries: Vec<ShowdownEntry>,
        pot_steps: Vec<PotDescriptor>,
        pacing: PayoutPacing,
    ) {
        // Recompute each seat's primary vs. meaningful kicker highlights against all other
        // showdown hands, and mark the overall strongest hand winner(s).
        let all_evals: Vec<EvaluatedHand> = showdown_entries.iter().map(|e| e.evaluated).collect();
        for (idx, entry) in showdown_entries.iter_mut().enumerate() {
            let opponents: Vec<EvaluatedHand> = all_evals
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != idx)
                .map(|(_, &ev)| ev)
                .collect();
            entry.recompute_highlights(&opponents);
        }

        if let Some(best_rank) = showdown_entries.iter().map(|e| e.hand_rank).max() {
            for entry in &mut showdown_entries {
                entry.is_best_hand_winner = entry.hand_rank == best_rank;
            }
        }

        let stages = build_stages(showdown_entries.len(), pot_steps.len(), pacing);

        self.showdown_entries = showdown_entries;
        self.pot_steps = pot_steps;
        self.timeline = StageTimeline::from_stages(stages);
        self.last_sound_stage = None;
        self.reveal_sound_stage = None;
        self.land_sound_stage = None;
        self.pending_sounds.clear();
        self.emit_stage_sounds();
    }

    /// Updates pacing live for any upcoming stages in the currently active resolution.
    pub fn set_pacing(&mut self, pacing: PayoutPacing) {
        let Some((&current, _)) = self.timeline.current() else {
            return;
        };
        let upcoming = build_upcoming_after(
            current,
            self.showdown_entries.len(),
            self.pot_steps.len(),
            pacing,
        );
        self.timeline.replace_upcoming_stages(upcoming);
    }

    pub fn has_resolution(&self) -> bool {
        !self.timeline.is_empty()
    }

    pub fn is_animating(&self) -> bool {
        self.timeline.is_animating()
    }

    pub fn is_finished(&self) -> bool {
        self.timeline.is_finished()
    }

    /// Returns `true` once the resolution timeline has reached the winnings/payout phase
    /// (so net-loss badges can appear alongside pot awards).
    pub fn is_in_payout_phase(&self) -> bool {
        self.timeline.is_finished()
            || matches!(
                self.timeline.current(),
                Some((ResolutionStage::WaitPayoutPrompt { .. }, _))
                    | Some((ResolutionStage::AwardPot { .. }, _))
            )
    }

    pub fn has_showdown_cards(&self) -> bool {
        !self.showdown_entries.is_empty()
    }

    /// Advances the active timed stage by `dt_secs`. Returns `true` if still animating.
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        let running = self.timeline.tick(dt_secs);
        self.emit_stage_sounds();
        running
    }

    /// Advances past a click prompt or skips the current timed stage by one step.
    pub fn advance_on_click(&mut self) -> bool {
        let advanced = self.timeline.advance_on_click();
        if advanced {
            self.emit_stage_sounds();
        }
        advanced
    }

    /// Compact key representing discrete UI milestones (stage transitions and
    /// badge/checkmark reveal thresholds). When this key is unchanged across a 16ms
    /// tick, static table UI (seats, pots, board, log) does not need to be re-synced.
    pub fn discrete_state_key(&self) -> (usize, bool, bool, bool) {
        let idx = self.timeline.stage_index();
        match self.timeline.current() {
            Some((ResolutionStage::RevealSeat { .. }, t)) => (idx, t >= 0.14, false, false),
            Some((ResolutionStage::AwardPot { .. }, t)) => (idx, false, t >= 0.72, t >= 0.85),
            _ => (idx, false, false, self.timeline.is_finished()),
        }
    }

    /// Returns which lightweight per-frame animation payload is actively interpolating.
    pub fn active_frame_kind(&self) -> ActiveFrameKind {
        match self.timeline.current() {
            Some((ResolutionStage::PresentCards, _)) => ActiveFrameKind::PresentCards,
            Some((ResolutionStage::WinnerSpotlight, _)) => ActiveFrameKind::WinnerSpotlight,
            Some((ResolutionStage::AwardPot { .. }, _)) => ActiveFrameKind::AwardPot,
            _ => ActiveFrameKind::Static,
        }
    }

    /// Seats whose tucked mini-cards should be hidden because their enlarged showdown cards are on the felt.
    pub fn showdown_seat_ids(&self) -> Vec<usize> {
        self.showdown_entries.iter().map(|e| e.seat).collect()
    }

    /// Top-of-table stage banner (title + click prompt).
    pub fn stage_banner(&self) -> StageBannerState {
        let Some((stage, _)) = self.timeline.current() else {
            return StageBannerState::default();
        };

        let waiting = self.timeline.is_waiting_for_click();
        let clickable = self.timeline.can_advance_on_click();

        match *stage {
            ResolutionStage::PresentCards => StageBannerState {
                title: "Showdown".to_string(),
                prompt: "Click to continue".to_string(),
                clickable,
                waiting_for_click: false,
            },
            ResolutionStage::WaitRevealPrompt { entry_index } => {
                let (title, prompt) = if entry_index == 0 {
                    (
                        "Showdown".to_string(),
                        "Click anywhere to reveal hands".to_string(),
                    )
                } else {
                    (
                        format!(
                            "Showdown ({}/{})",
                            entry_index + 1,
                            self.showdown_entries.len()
                        ),
                        "Click anywhere to reveal next hand".to_string(),
                    )
                };
                StageBannerState {
                    title,
                    prompt,
                    clickable,
                    waiting_for_click: waiting,
                }
            }
            ResolutionStage::RevealSeat { entry_index } => StageBannerState {
                title: format!(
                    "Revealing Hands ({}/{})",
                    entry_index + 1,
                    self.showdown_entries.len()
                ),
                prompt: "Click anywhere to skip".to_string(),
                clickable,
                waiting_for_click: false,
            },
            ResolutionStage::WaitSpotlightPrompt => StageBannerState {
                title: "All Hands Revealed".to_string(),
                prompt: "Click anywhere to announce winner".to_string(),
                clickable,
                waiting_for_click: waiting,
            },
            ResolutionStage::WinnerSpotlight => StageBannerState {
                title: "Best Hand!".to_string(),
                prompt: "Click anywhere to continue".to_string(),
                clickable,
                waiting_for_click: false,
            },
            ResolutionStage::WaitPayoutPrompt { pot_step_index } => {
                let (title, prompt) = if let Some(pot) = self.pot_steps.get(pot_step_index) {
                    if self.pot_steps.len() > 1 {
                        (
                            format!("Next: {} (${})", pot.label, pot.amount),
                            format!("Click anywhere to award {}", pot.label),
                        )
                    } else {
                        (
                            "Distribute Pot".to_string(),
                            format!("Click anywhere to award ${}", pot.amount),
                        )
                    }
                } else {
                    (
                        "Distribute Pots".to_string(),
                        "Click anywhere to award chips".to_string(),
                    )
                };
                StageBannerState {
                    title,
                    prompt,
                    clickable,
                    waiting_for_click: waiting,
                }
            }
            ResolutionStage::AwardPot { pot_step_index } => {
                let title = self
                    .pot_steps
                    .get(pot_step_index)
                    .map(|p| format!("Awarding {} (${})", p.label, p.amount))
                    .unwrap_or_else(|| "Awarding Pot".to_string());
                StageBannerState {
                    title,
                    prompt: "Click anywhere to skip".to_string(),
                    clickable,
                    waiting_for_click: false,
                }
            }
        }
    }

    /// Identifies which seat (or winner spotlight) currently owns the active card highlight.
    ///
    /// Highlights persist across click-through wait stages (`WaitRevealPrompt`, `WaitSpotlightPrompt`,
    /// `WaitPayoutPrompt { pot_step_index: 0 }`) until the user clicks to begin the next stage!
    fn active_highlight_source(&self) -> HighlightSource {
        let Some((stage, progress)) = self.timeline.current() else {
            return HighlightSource::None;
        };
        match *stage {
            ResolutionStage::RevealSeat { entry_index } if progress >= 0.14 => {
                HighlightSource::Seat(entry_index)
            }
            ResolutionStage::WaitRevealPrompt { entry_index } if entry_index > 0 => {
                HighlightSource::Seat(entry_index - 1)
            }
            ResolutionStage::WaitSpotlightPrompt if !self.showdown_entries.is_empty() => {
                HighlightSource::Seat(self.showdown_entries.len() - 1)
            }
            ResolutionStage::WinnerSpotlight
            | ResolutionStage::WaitPayoutPrompt { pot_step_index: 0 } => HighlightSource::Winners,
            _ => HighlightSource::None,
        }
    }

    /// Returns `(highlight_kind, rarity_tier)` for each of the 5 community card slots.
    ///
    /// `highlight_kind`: `0` = none, `1` = primary made hand, `2` = kicker tiebreaker.
    pub fn board_highlights(&self) -> [(i32, i32); 5] {
        let mut out = [(0, 0); 5];
        match self.active_highlight_source() {
            HighlightSource::Seat(entry_index) => {
                if let Some(entry) = self.showdown_entries.get(entry_index) {
                    let tier = entry.rarity.as_i32();
                    for (idx, &kind) in entry.board_highlight_kinds.iter().enumerate() {
                        if kind > 0 {
                            out[idx] = (kind, tier);
                        }
                    }
                }
            }
            HighlightSource::Winners => {
                let tier = RarityTier::Mythic.as_i32();
                for entry in &self.showdown_entries {
                    if entry.is_best_hand_winner {
                        for (idx, &kind) in entry.board_highlight_kinds.iter().enumerate() {
                            if kind > 0 && (out[idx].0 == 0 || kind == 1) {
                                out[idx] = (kind, tier);
                            }
                        }
                    }
                }
            }
            HighlightSource::None => {}
        }
        out
    }

    /// Builds enlarged table-side showdown hands for all participating players.
    pub fn showdown_hands(&self, seat_count: usize) -> Vec<ShowdownHandData> {
        if self.showdown_entries.is_empty() {
            return Vec::new();
        }

        let current = self.timeline.current();
        let move_progress = match current {
            Some((ResolutionStage::PresentCards, t)) => easing::ease_out_back(t).clamp(0.0, 1.08),
            _ => 1.0,
        };

        let highlight_source = self.active_highlight_source();
        let is_spotlight = matches!(highlight_source, HighlightSource::Winners);

        self.showdown_entries
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                let already_revealed = self.timeline.completed_stages().iter().any(|s| {
                    matches!(
                        s.payload,
                        ResolutionStage::RevealSeat { entry_index } if entry_index == idx
                    )
                });
                let active_reveal = match current {
                    Some((ResolutionStage::RevealSeat { entry_index }, t))
                        if *entry_index == idx =>
                    {
                        Some(t)
                    }
                    _ => None,
                };

                let face_up = already_revealed || active_reveal.is_some();
                let show_badge = already_revealed || active_reveal.is_some_and(|t| t >= 0.14);
                let is_highlighted_seat = match highlight_source {
                    HighlightSource::Seat(seat_idx) => seat_idx == idx,
                    HighlightSource::Winners => entry.is_best_hand_winner,
                    HighlightSource::None => false,
                };
                let highlight_tier = if is_spotlight && entry.is_best_hand_winner {
                    RarityTier::Mythic.as_i32()
                } else {
                    entry.rarity.as_i32()
                };

                let left_kind = if is_highlighted_seat {
                    entry.hole_highlight_kinds[0]
                } else {
                    0
                };
                let right_kind = if is_highlighted_seat {
                    entry.hole_highlight_kinds[1]
                } else {
                    0
                };

                let left_card = entry.hole_cards.first().map_or_else(empty_card_slot, |&c| {
                    card_to_slint_highlighted(c, face_up, true, left_kind, highlight_tier)
                });
                let right_card = entry.hole_cards.get(1).map_or_else(empty_card_slot, |&c| {
                    card_to_slint_highlighted(c, face_up, true, right_kind, highlight_tier)
                });

                let (ox, oy) = seat_orbit(entry.seat, seat_count);
                ShowdownHandData {
                    seat_index: entry.seat as i32,
                    orbit_x: ox,
                    orbit_y: oy,
                    move_progress,
                    left_card,
                    right_card,
                    hand_label: SharedString::from(entry.hand_label.as_str()),
                    rarity_tier: entry.rarity.as_i32(),
                    show_badge,
                    is_active_reveal: matches!(highlight_source, HighlightSource::Seat(s) if s == idx),
                    is_spotlight_winner: is_spotlight && entry.is_best_hand_winner,
                }
            })
            .collect()
    }

    /// Flashy winner spotlight banner data during `ResolutionStage::WinnerSpotlight`.
    pub fn winner_spotlight(&self, seat_names: &[String]) -> WinnerSpotlightState {
        let Some((ResolutionStage::WinnerSpotlight, t)) = self.timeline.current() else {
            return WinnerSpotlightState::default();
        };

        let winners: Vec<&ShowdownEntry> = self
            .showdown_entries
            .iter()
            .filter(|e| e.is_best_hand_winner)
            .collect();
        let Some(first) = winners.first() else {
            return WinnerSpotlightState::default();
        };

        let title = if winners.len() == 1 {
            let name = seat_name_or_default(first.seat, seat_names);
            format!("{name} Wins!")
        } else {
            let names: Vec<String> = winners
                .iter()
                .map(|w| seat_name_or_default(w.seat, seat_names))
                .collect();
            format!("Split Pot — {}", names.join(" & "))
        };

        WinnerSpotlightState {
            visible: true,
            title,
            hand_label: first.hand_label.clone(),
            rarity_tier: first.rarity.as_i32(),
            pulse: easing::pulse(t, 3.0),
        }
    }

    pub fn is_pot_animating(&self, pot_index: usize) -> bool {
        match self.timeline.current() {
            Some((ResolutionStage::AwardPot { pot_step_index }, _)) => self
                .pot_steps
                .get(*pot_step_index)
                .is_some_and(|p| p.pot_index == pot_index),
            _ => false,
        }
    }

    pub fn is_pot_resolved(&self, pot_index: usize) -> bool {
        if self.timeline.is_finished() {
            return self.pot_steps.iter().any(|p| p.pot_index == pot_index);
        }
        let completed = self.timeline.completed_stages().iter().any(|s| {
            matches!(s.payload, ResolutionStage::AwardPot { pot_step_index }
                if self.pot_steps.get(pot_step_index).is_some_and(|p| p.pot_index == pot_index))
        });
        if completed {
            return true;
        }
        matches!(
            self.timeline.current(),
            Some((ResolutionStage::AwardPot { pot_step_index }, t))
                if t >= 0.85 && self.pot_steps.get(*pot_step_index).is_some_and(|p| p.pot_index == pot_index)
        )
    }

    /// Seats whose win/net-profit badge should now be visible (revealed as their pot chips land).
    pub fn revealed_winner_seats(&self) -> Vec<usize> {
        let mut seats = Vec::new();
        for (step_idx, pot) in self.pot_steps.iter().enumerate() {
            let revealed = self.timeline.is_finished()
                || self.timeline.completed_stages().iter().any(|s| {
                    matches!(
                        s.payload,
                        ResolutionStage::AwardPot { pot_step_index } if pot_step_index == step_idx
                    )
                })
                || matches!(
                    self.timeline.current(),
                    Some((ResolutionStage::AwardPot { pot_step_index }, t))
                        if *pot_step_index == step_idx && t >= 0.72
                );
            if revealed {
                for &(seat, _) in &pot.awards {
                    if !seats.contains(&seat) {
                        seats.push(seat);
                    }
                }
            }
        }
        seats
    }

    /// Seats to highlight with the eligible-pot ring.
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
        match self.timeline.current() {
            Some((ResolutionStage::AwardPot { pot_step_index }, _))
            | Some((ResolutionStage::WaitPayoutPrompt { pot_step_index }, _)) => self
                .pot_steps
                .get(*pot_step_index)
                .map(|p| p.eligible_seats.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Computes animated flying chip packets during `ResolutionStage::AwardPot`.
    pub fn flying_chips(&self, seat_count: usize) -> Vec<FlyingChipData> {
        let Some((ResolutionStage::AwardPot { pot_step_index }, t)) = self.timeline.current()
        else {
            return Vec::new();
        };
        let Some(step) = self.pot_steps.get(*pot_step_index) else {
            return Vec::new();
        };

        let flight_t = ((t - 0.06) / 0.78).clamp(0.0, 1.0);
        let eased = easing::ease_out_cubic(flight_t);
        let arc_lift = easing::arch(eased);

        let opacity = if t < 0.06 {
            t / 0.06
        } else if t > 0.86 {
            ((1.0 - t) / 0.14).clamp(0.0, 1.0)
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

    /// Bottom payout banner text & kind (rendered cleanly with word-wrap, never truncated).
    pub fn payout_banner(&self, seat_names: &[String]) -> (String, i32) {
        if let Some((ResolutionStage::AwardPot { pot_step_index }, _)) = self.timeline.current()
            && let Some(step) = self.pot_steps.get(*pot_step_index)
        {
            let detail = if step.kind == PotKind::Uncalled && step.awards.len() == 1 {
                let name = seat_name_or_default(step.awards[0].0, seat_names);
                format!("Returned ${} to {name}", step.awards[0].1)
            } else if step.awards.len() == 1 {
                let name = seat_name_or_default(step.awards[0].0, seat_names);
                format!("{name} won ${}", step.awards[0].1)
            } else {
                step.winner_summary.clone()
            };
            return (
                format!("{} (${})  →  {detail}", step.label, step.amount),
                step.kind.as_i32(),
            );
        }

        if self.timeline.is_finished() && self.pot_steps.len() > 1 {
            let lines: Vec<String> = self
                .pot_steps
                .iter()
                .map(|s| format!("{}: {}", s.label, s.winner_summary))
                .collect();
            return (lines.join("\n"), PotKind::Side.as_i32());
        }

        (String::new(), 0)
    }

    pub fn to_slint_pots(
        &self,
        descriptors: &[PotDescriptor],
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
                is_resolved: self.is_pot_resolved(d.pot_index),
                is_animating: self.is_pot_animating(d.pot_index),
                is_selected: selected_pot == Some(d.pot_index),
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HighlightSource {
    None,
    Seat(usize),
    Winners,
}

fn build_stages(
    showdown_count: usize,
    pot_count: usize,
    pacing: PayoutPacing,
) -> Vec<Stage<ResolutionStage>> {
    let mut stages: Vec<Stage<ResolutionStage>> = Vec::new();
    if showdown_count > 0 {
        stages.push(Stage::timed(
            ResolutionStage::PresentCards,
            PRESENT_CARDS_SECS,
        ));
        stages.extend(build_upcoming_after(
            ResolutionStage::PresentCards,
            showdown_count,
            pot_count,
            pacing,
        ));
    } else if pot_count > 0 {
        append_pot_stages(&mut stages, 0, pot_count, false, pacing);
    }
    stages
}

fn build_upcoming_after(
    current: ResolutionStage,
    showdown_count: usize,
    pot_count: usize,
    pacing: PayoutPacing,
) -> Vec<Stage<ResolutionStage>> {
    let mut out = Vec::new();
    match current {
        ResolutionStage::PresentCards => {
            if showdown_count > 0 {
                out.push(Stage::wait_for_click(ResolutionStage::WaitRevealPrompt {
                    entry_index: 0,
                }));
                append_showdown_from(&mut out, 0, showdown_count, pacing);
                append_pot_stages(&mut out, 0, pot_count, true, pacing);
            }
        }
        ResolutionStage::WaitRevealPrompt { entry_index } => {
            append_showdown_from(&mut out, entry_index, showdown_count, pacing);
            append_pot_stages(&mut out, 0, pot_count, true, pacing);
        }
        ResolutionStage::RevealSeat { entry_index } => {
            let next = entry_index + 1;
            if next < showdown_count {
                if pacing == PayoutPacing::StepByStep {
                    out.push(Stage::wait_for_click(ResolutionStage::WaitRevealPrompt {
                        entry_index: next,
                    }));
                }
                append_showdown_from(&mut out, next, showdown_count, pacing);
            } else {
                append_spotlight(&mut out, pacing);
            }
            append_pot_stages(&mut out, 0, pot_count, true, pacing);
        }
        ResolutionStage::WaitSpotlightPrompt => {
            out.push(Stage::timed(
                ResolutionStage::WinnerSpotlight,
                WINNER_SPOTLIGHT_SECS,
            ));
            append_pot_stages(&mut out, 0, pot_count, true, pacing);
        }
        ResolutionStage::WinnerSpotlight => {
            append_pot_stages(&mut out, 0, pot_count, true, pacing);
        }
        ResolutionStage::WaitPayoutPrompt { pot_step_index } => {
            if pot_step_index < pot_count {
                out.push(Stage::timed(
                    ResolutionStage::AwardPot { pot_step_index },
                    AWARD_POT_SECS,
                ));
                append_pot_stages(&mut out, pot_step_index + 1, pot_count, false, pacing);
            }
        }
        ResolutionStage::AwardPot { pot_step_index } => {
            append_pot_stages(&mut out, pot_step_index + 1, pot_count, false, pacing);
        }
    }
    out
}

fn append_showdown_from(
    out: &mut Vec<Stage<ResolutionStage>>,
    start_idx: usize,
    showdown_count: usize,
    pacing: PayoutPacing,
) {
    for i in start_idx..showdown_count {
        if i > start_idx && pacing == PayoutPacing::StepByStep {
            out.push(Stage::wait_for_click(ResolutionStage::WaitRevealPrompt {
                entry_index: i,
            }));
        }
        out.push(Stage::timed(
            ResolutionStage::RevealSeat { entry_index: i },
            REVEAL_SEAT_SECS,
        ));
    }
    append_spotlight(out, pacing);
}

fn append_spotlight(out: &mut Vec<Stage<ResolutionStage>>, pacing: PayoutPacing) {
    if pacing == PayoutPacing::StepByStep {
        out.push(Stage::wait_for_click(ResolutionStage::WaitSpotlightPrompt));
    }
    out.push(Stage::timed(
        ResolutionStage::WinnerSpotlight,
        WINNER_SPOTLIGHT_SECS,
    ));
}

fn append_pot_stages(
    out: &mut Vec<Stage<ResolutionStage>>,
    start_pot: usize,
    pot_count: usize,
    prompt_before_first_in_auto: bool,
    pacing: PayoutPacing,
) {
    if start_pot >= pot_count {
        return;
    }
    match pacing {
        PayoutPacing::AutoSlow => {
            if prompt_before_first_in_auto {
                out.push(Stage::wait_for_click(ResolutionStage::WaitPayoutPrompt {
                    pot_step_index: start_pot,
                }));
            }
            for k in start_pot..pot_count {
                out.push(Stage::timed(
                    ResolutionStage::AwardPot { pot_step_index: k },
                    AWARD_POT_SECS,
                ));
            }
        }
        PayoutPacing::StepByStep => {
            for k in start_pot..pot_count {
                out.push(Stage::wait_for_click(ResolutionStage::WaitPayoutPrompt {
                    pot_step_index: k,
                }));
                out.push(Stage::timed(
                    ResolutionStage::AwardPot { pot_step_index: k },
                    AWARD_POT_SECS,
                ));
            }
        }
    }
}

fn seat_name_or_default(seat: usize, seat_names: &[String]) -> String {
    seat_names
        .get(seat)
        .cloned()
        .unwrap_or_else(|| format!("Seat {}", seat + 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use poker_engine::{Pot, TexasHoldem, Variant};

    fn parse_cards(s: &str) -> Vec<Card> {
        s.split_whitespace()
            .map(|tok| tok.parse::<Card>().expect("valid card"))
            .collect()
    }

    #[test]
    fn rarity_tiers_map_all_categories_cleanly() {
        assert_eq!(
            RarityTier::from_hand_rank(HandRank::new(HandCategory::HighCard, [14, 13, 9, 5, 2])),
            RarityTier::Common
        );
        assert_eq!(
            RarityTier::from_hand_rank(HandRank::new(HandCategory::OnePair, [10, 14, 9, 5, 0])),
            RarityTier::Uncommon
        );
        assert_eq!(
            RarityTier::from_hand_rank(HandRank::new(HandCategory::TwoPair, [13, 9, 14, 0, 0])),
            RarityTier::Rare
        );
        assert_eq!(
            RarityTier::from_hand_rank(HandRank::new(HandCategory::Flush, [14, 11, 8, 4, 2])),
            RarityTier::Epic
        );
        assert_eq!(
            RarityTier::from_hand_rank(HandRank::new(HandCategory::FullHouse, [10, 6, 0, 0, 0])),
            RarityTier::Legendary
        );
        assert_eq!(
            RarityTier::from_hand_rank(HandRank::new(HandCategory::StraightFlush, [14, 0, 0, 0, 0])),
            RarityTier::Mythic
        );
    }

    #[test]
    fn showdown_sequencer_steps_through_reveals_highlights_spotlight_and_payouts() {
        let holdem = TexasHoldem::no_limit();
        let board = parse_cards("Ah Kh 9h 4c 2d");
        let hole0 = parse_cards("Qh Jh"); // Flush (Epic)
        let hole1 = parse_cards("Ac Ad"); // Three of a Kind (Rare)

        let eval0 = holdem.evaluate_best_hand(&hole0, &board).unwrap();
        let eval1 = holdem.evaluate_best_hand(&hole1, &board).unwrap();

        let entries = vec![
            ShowdownEntry::new(0, hole0, eval0.rank, eval0.best_five, &board),
            ShowdownEntry::new(1, hole1, eval1.rank, eval1.best_five, &board),
        ];

        let names = vec!["Alice".into(), "Bob".into()];
        let pots = vec![Pot {
            amount: 400,
            eligible_seats: vec![0, 1],
        }];
        let awards = vec![(0, vec![(0, 400)])];
        let pot_steps = crate::screens::active_table::payouts::describe_pots(
            &pots,
            &names,
            &awards,
            true,
            true,
            &[0, 1],
        );

        let mut seq = HandResolutionSequencer::default();
        seq.start(entries, pot_steps, PayoutPacing::StepByStep);

        // 1. Starts in PresentCards -> tick to finish -> lands on WaitRevealPrompt.
        assert!(seq.is_animating());
        assert!(!seq.tick(PRESENT_CARDS_SECS + 0.05));
        assert!(seq.stage_banner().waiting_for_click);
        assert_eq!(seq.stage_banner().title, "Showdown");

        // 2. Click starts RevealSeat(0).
        assert!(seq.advance_on_click());
        assert!(seq.tick(0.6)); // past flip threshold -> board cards 0, 1, 2 (hearts) highlighted as primary (1)
        let hl = seq.board_highlights();
        assert_eq!(hl[0].0, 1);
        assert_eq!(hl[1].0, 1);
        assert_eq!(hl[2].0, 1);
        assert_eq!(hl[3].0, 0);
        assert_eq!(hl[4].0, 0);

        // 3. Click mid-reveal skips seat 0 -> StepByStep pauses before seat 1, keeping seat 0's highlight active!
        assert!(seq.advance_on_click());
        assert!(seq.stage_banner().waiting_for_click);
        let held_hl = seq.board_highlights();
        assert_eq!(held_hl[0].0, 1);
        assert_eq!(held_hl[1].0, 1);
        assert_eq!(held_hl[2].0, 1);

        assert!(seq.advance_on_click());
        assert!(seq.tick(0.6));
        let hands = seq.showdown_hands(2);
        assert!(hands[0].show_badge);
        assert!(hands[1].show_badge);
        // Board highlight moved to seat 1's Trips Aces (Ah primary=1, Kh best kicker=2, 9h not needed=0).
        let hl2 = seq.board_highlights();
        assert_eq!(hl2[0].0, 1);
        assert_eq!(hl2[1].0, 2);
        assert_eq!(hl2[2].0, 0);

        // 4. Click skips seat 1 -> StepByStep pauses before WinnerSpotlight, keeping seat 1's highlight!
        assert!(seq.advance_on_click());
        assert!(seq.stage_banner().waiting_for_click);
        assert_eq!(seq.board_highlights()[0].0, 1);
        assert_eq!(seq.board_highlights()[1].0, 2);

        assert!(seq.advance_on_click());
        let spotlight = seq.winner_spotlight(&names);
        assert!(spotlight.visible);
        assert_eq!(spotlight.title, "Alice Wins!");
        assert_eq!(spotlight.hand_label, "Flush");

        // 5. Click skips spotlight -> WaitPayoutPrompt (StepByStep), holding winner highlight until click!
        assert!(seq.advance_on_click());
        assert!(seq.stage_banner().waiting_for_click);
        assert_eq!(seq.board_highlights()[0].0, 1);

        // 6. Click starts AwardPot(0) -> highlight clears as chips fly -> tick to finish.
        assert!(seq.advance_on_click());
        assert_eq!(seq.board_highlights()[0].0, 0);
        assert!(seq.tick(0.5));
        assert_eq!(seq.flying_chips(2).len(), 1);
        assert!(!seq.tick(AWARD_POT_SECS));
        assert!(seq.is_finished());
        assert_eq!(seq.revealed_winner_seats(), vec![0]);
    }

    #[test]
    fn switching_to_step_by_step_mid_showdown_takes_effect_immediately() {
        let holdem = TexasHoldem::no_limit();
        let board = parse_cards("Ah Kh 9h 4c 2d");
        let hole0 = parse_cards("Qh Jh");
        let hole1 = parse_cards("Ac Ad");
        let eval0 = holdem.evaluate_best_hand(&hole0, &board).unwrap();
        let eval1 = holdem.evaluate_best_hand(&hole1, &board).unwrap();
        let entries = vec![
            ShowdownEntry::new(0, hole0, eval0.rank, eval0.best_five, &board),
            ShowdownEntry::new(1, hole1, eval1.rank, eval1.best_five, &board),
        ];
        let names = vec!["Alice".into(), "Bob".into()];
        let pots = vec![Pot {
            amount: 400,
            eligible_seats: vec![0, 1],
        }];
        let awards = vec![(0, vec![(0, 400)])];
        let pot_steps = crate::screens::active_table::payouts::describe_pots(
            &pots,
            &names,
            &awards,
            true,
            true,
            &[0, 1],
        );

        let mut seq = HandResolutionSequencer::default();
        seq.start(entries, pot_steps, PayoutPacing::AutoSlow);
        // Move past PresentCards -> WaitRevealPrompt(0)
        assert!(!seq.tick(PRESENT_CARDS_SECS + 0.1));
        assert!(seq.advance_on_click()); // Now on RevealSeat(0) in AutoSlow

        // User switches to StepByStep mid-reveal!
        seq.set_pacing(PayoutPacing::StepByStep);
        // Finishing RevealSeat(0) now pauses for click before RevealSeat(1).
        assert!(!seq.tick(REVEAL_SEAT_SECS + 0.1));
        assert!(seq.stage_banner().waiting_for_click);
    }

    #[test]
    fn resolution_sequencer_emits_showdown_reveal_spotlight_and_payout_sounds() {
        let holdem = TexasHoldem::no_limit();
        let board = parse_cards("Ah Kh 9h 4c 2d");
        let hole0 = parse_cards("Qh Jh"); // Flush (Epic -> High reveal)
        let hole1 = parse_cards("Ac 3d"); // One Pair (Uncommon -> Low reveal)
        let eval0 = holdem.evaluate_best_hand(&hole0, &board).unwrap();
        let eval1 = holdem.evaluate_best_hand(&hole1, &board).unwrap();
        let entries = vec![
            ShowdownEntry::new(0, hole0, eval0.rank, eval0.best_five, &board),
            ShowdownEntry::new(1, hole1, eval1.rank, eval1.best_five, &board),
        ];
        let names = vec!["Alice".into(), "Bob".into()];
        let pots = vec![Pot {
            amount: 400,
            eligible_seats: vec![0, 1],
        }];
        let awards = vec![(0, vec![(0, 400)])];
        let pot_steps = crate::screens::active_table::payouts::describe_pots(
            &pots,
            &names,
            &awards,
            true,
            true,
            &[0, 1],
        );

        let mut seq = HandResolutionSequencer::default();
        seq.start(entries, pot_steps, PayoutPacing::AutoSlow);
        let mut cues = seq.drain_sounds();

        // Step through all timed and prompt stages until finished.
        for _ in 0..400 {
            if seq.is_finished() {
                break;
            }
            if seq.stage_banner().waiting_for_click {
                seq.advance_on_click();
            } else {
                seq.tick(0.1);
            }
            cues.extend(seq.drain_sounds());
        }

        assert!(seq.is_finished());
        assert!(cues.contains(&SoundCue::ShowdownPresent));
        assert!(cues.contains(&SoundCue::CardFlip));
        assert!(cues.contains(&SoundCue::ShowdownRevealHigh));
        assert!(cues.contains(&SoundCue::ShowdownRevealLow));
        assert!(cues.contains(&SoundCue::WinnerSpotlight));
        assert!(cues.contains(&SoundCue::PotAwardLaunch));
        assert!(cues.contains(&SoundCue::PotAwardLand));
    }
}
