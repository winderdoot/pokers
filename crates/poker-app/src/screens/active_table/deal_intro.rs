use poker_engine::Card;
use slint::SharedString;

use crate::animations::CardAnimation;
use crate::animations::casino_wash::CasinoWashAnimation;
use crate::animations::easing::{arch, ease_in_out_cubic, ease_out_cubic, lerp, segment};
use crate::animations::grand_shuffle::GrandShuffleAnimation;
use crate::animations::quick_cut::QuickCutAnimation;
use crate::animations::riffle_shuffle::RiffleShuffleAnimation;
use crate::animations::timeline::{Stage, StageTimeline};
use crate::audio::SoundCue;
use crate::models::card::card_to_slint;
use crate::models::options::ShuffleStyle;
use crate::models::seat::seat_orbit;
use crate::{BoardRevealCardData, DealingCardData, DeckPoseData, TableMarkerData};

const RIFFLE_PLAYBACK_RATE: f32 = 1.45;
const QUICK_CUT_PLAYBACK_RATE: f32 = 1.25;
const CASINO_WASH_PLAYBACK_RATE: f32 = 1.35;
const GRAND_PLAYBACK_RATE: f32 = 1.65;
const DEAL_CARD_STAGGER_SECS: f32 = 0.14;
const DEAL_CARD_FLIGHT_SECS: f32 = 0.24;
const PICKUP_HANDS_SECS: f32 = 0.44;
const PARK_DECK_SECS: f32 = 0.55;

/// Compact deck/card scale used during shuffle, dealing, and before parking beside the board.
pub const DEAL_SCALE: f32 = 0.65;

const BOARD_CARD_STAGGER_SECS: f32 = 0.16;
const BOARD_STREET_GAP_SECS: f32 = 0.34;
const BOARD_CARD_FLIGHT_SECS: f32 = 0.50;

/// Resting position of the 72x102 deck directly to the left of the 5 community card slots.
pub const REST_DECK_X_NORM: f32 = -0.64;
pub const REST_DECK_Y_NORM: f32 = 0.08;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DealStage {
    Shuffle,
    DealPass,
    PickUpHands,
    ParkDeckAndRevealSlots,
}

#[derive(Debug, Clone, Copy)]
struct DealAssignment {
    seat: usize,
    card_slot: usize, // 0 or 1
    launch_time: f32,
}

/// Pure-Rust sequencer for the start-of-hand choreography:
/// 1. Shuffle deck reusing the exact `CardAnimation`s from the Animation Viewer (`Riffle` or `Grand`)
/// 2. Deal 2 clockwise rounds from the dealer, rotating each card toward its player
/// 3. Pick up hands into portraits / bottom hole dock while parking the deck beside the board
#[derive(Default)]
pub struct DealIntroSequencer {
    timeline: StageTimeline<DealStage>,
    dealer_seat: usize,
    seat_count: usize,
    viewer_seat: Option<usize>,
    shuffle_style: ShuffleStyle,
    shuffle_anim: Option<Box<dyn CardAnimation>>,
    assignments: Vec<DealAssignment>,
    deal_total_secs: f32,
    speed_multiplier: f32,
    has_active_table: bool,
    shuffle_cue_index: usize,
    dealt_sound_count: usize,
    pickup_sound_emitted: bool,
    pending_sounds: Vec<SoundCue>,
}

impl DealIntroSequencer {
    pub fn clear(&mut self) {
        self.timeline.clear();
        self.assignments.clear();
        self.shuffle_anim = None;
        self.speed_multiplier = 1.0;
        self.has_active_table = false;
        self.shuffle_cue_index = 0;
        self.dealt_sound_count = 0;
        self.pickup_sound_emitted = false;
        self.pending_sounds.clear();
    }

    pub fn drain_sounds(&mut self) -> Vec<SoundCue> {
        std::mem::take(&mut self.pending_sounds)
    }

    /// Starts the intro animation for a newly dealt hand.
    /// `dealt_seats` should already be in clockwise order starting left of the dealer button.
    pub fn start(
        &mut self,
        dealer_seat: usize,
        dealt_seats: &[usize],
        seat_count: usize,
        viewer_seat: Option<usize>,
        shuffle_style: ShuffleStyle,
    ) {
        self.dealer_seat = dealer_seat;
        self.seat_count = seat_count;
        self.viewer_seat = viewer_seat;
        self.shuffle_style = shuffle_style;
        self.speed_multiplier = 1.0;
        self.has_active_table = seat_count > 0;

        // Build 2 clockwise rounds of card assignments.
        let mut assignments = Vec::with_capacity(dealt_seats.len() * 2);
        let mut idx = 0usize;
        for card_slot in 0..2 {
            for &seat in dealt_seats {
                assignments.push(DealAssignment {
                    seat,
                    card_slot,
                    launch_time: idx as f32 * DEAL_CARD_STAGGER_SECS,
                });
                idx += 1;
            }
        }
        let deal_total_secs = if assignments.is_empty() {
            0.01
        } else {
            (assignments.len() - 1) as f32 * DEAL_CARD_STAGGER_SECS + DEAL_CARD_FLIGHT_SECS + 0.08
        };

        self.assignments = assignments;
        self.deal_total_secs = deal_total_secs;
        self.shuffle_cue_index = 0;
        self.dealt_sound_count = 0;
        self.pickup_sound_emitted = false;
        self.pending_sounds.clear();

        let mut stages = Vec::new();
        self.shuffle_anim = match shuffle_style {
            ShuffleStyle::Riffle => {
                let anim: Box<dyn CardAnimation> = Box::new(RiffleShuffleAnimation::new());
                let dur = anim.duration_secs() / RIFFLE_PLAYBACK_RATE;
                stages.push(Stage::timed(DealStage::Shuffle, dur));
                Some(anim)
            }
            ShuffleStyle::QuickCut => {
                let anim: Box<dyn CardAnimation> = Box::new(QuickCutAnimation::new());
                let dur = anim.duration_secs() / QUICK_CUT_PLAYBACK_RATE;
                stages.push(Stage::timed(DealStage::Shuffle, dur));
                Some(anim)
            }
            ShuffleStyle::CasinoWash => {
                let anim: Box<dyn CardAnimation> = Box::new(CasinoWashAnimation::new());
                let dur = anim.duration_secs() / CASINO_WASH_PLAYBACK_RATE;
                stages.push(Stage::timed(DealStage::Shuffle, dur));
                Some(anim)
            }
            ShuffleStyle::Grand => {
                let anim: Box<dyn CardAnimation> = Box::new(GrandShuffleAnimation::new());
                let dur = anim.duration_secs() / GRAND_PLAYBACK_RATE;
                stages.push(Stage::timed(DealStage::Shuffle, dur));
                Some(anim)
            }
            ShuffleStyle::Off => None,
        };

        if let Some(anim) = self.shuffle_anim.as_ref() {
            let cues = anim.sound_cues();
            while self.shuffle_cue_index < cues.len() && cues[self.shuffle_cue_index].0 <= 0.0 {
                self.pending_sounds.push(cues[self.shuffle_cue_index].1);
                self.shuffle_cue_index += 1;
            }
        }

        if !self.assignments.is_empty() {
            stages.push(Stage::timed(DealStage::DealPass, deal_total_secs));
            stages.push(Stage::timed(DealStage::PickUpHands, PICKUP_HANDS_SECS));
            stages.push(Stage::timed(DealStage::ParkDeckAndRevealSlots, PARK_DECK_SECS));
        }

        self.timeline = StageTimeline::from_stages(stages);
    }

    /// Returns `true` while the start-of-hand shuffle/deal/pickup animation is still playing.
    pub fn is_active(&self) -> bool {
        self.timeline.is_animating()
    }

    /// Returns `true` once `DealStage::PickUpHands` has finished (so the bottom hole dock and
    /// opponent tucked cards should be shown immediately while the deck parks beside the board).
    pub fn hands_picked_up(&self) -> bool {
        !matches!(
            self.timeline.current(),
            Some((
                DealStage::Shuffle | DealStage::DealPass | DealStage::PickUpHands,
                _
            ))
        )
    }

    /// Advances the intro animation by `dt_secs` (scaled by `speed_multiplier`).
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        let running = self.timeline.tick(dt_secs * self.speed_multiplier);
        match self.timeline.current() {
            Some((DealStage::Shuffle, stage_t)) => {
                if let Some(anim) = self.shuffle_anim.as_ref() {
                    let anim_elapsed = stage_t * anim.duration_secs();
                    let cues = anim.sound_cues();
                    while self.shuffle_cue_index < cues.len()
                        && anim_elapsed >= cues[self.shuffle_cue_index].0
                    {
                        self.pending_sounds.push(cues[self.shuffle_cue_index].1);
                        self.shuffle_cue_index += 1;
                    }
                }
            }
            Some((DealStage::DealPass, stage_t)) => {
                let elapsed = stage_t * self.deal_total_secs;
                while self.dealt_sound_count < self.assignments.len()
                    && elapsed >= self.assignments[self.dealt_sound_count].launch_time
                {
                    self.pending_sounds.push(SoundCue::CardDeal);
                    self.dealt_sound_count += 1;
                }
            }
            Some((DealStage::PickUpHands, _)) if !self.pickup_sound_emitted => {
                self.pending_sounds.push(SoundCue::CardPickup);
                self.pickup_sound_emitted = true;
            }
            _ => {}
        }
        running
    }

    /// First click speeds up playback (`3×`); second click skips straight to active play.
    pub fn speed_up_on_click(&mut self) -> bool {
        if !self.is_active() {
            return false;
        }
        if self.speed_multiplier < 2.5 {
            self.speed_multiplier = 3.0;
        } else {
            while self.timeline.advance_on_click() {}
        }
        true
    }

    /// Dealer's felt deck position, set clearly inward & slightly offset from the dealer's own
    /// hand landing zone so dealing cards to himself has a clean, natural travel arc.
    fn dealer_deck_pos(&self) -> (f32, f32) {
        let (ox, oy) = seat_orbit(self.dealer_seat, self.seat_count);
        (ox * 0.42 - oy * 0.14, oy * 0.34 + ox * 0.14)
    }

    /// Felt landing position for `seat`'s `card_slot` (`0` or `1`).
    fn seat_landing_pos(&self, seat: usize, card_slot: usize) -> (f32, f32) {
        let (ox, oy) = seat_orbit(seat, self.seat_count);
        let fan = if card_slot == 0 { -1.0 } else { 1.0 };
        let tx = -oy * 0.032 * fan;
        let ty = ox * 0.055 * fan;
        (ox * 0.78 + tx, oy * 0.70 + ty)
    }

    /// Opacity (`0.0..=1.0`) of the 5 community card slots on the felt:
    /// hidden during shuffle/deal/pickup, fading in smoothly as the deck parks and grows.
    pub fn board_slots_opacity(&self) -> f32 {
        match self.timeline.current() {
            Some((DealStage::Shuffle | DealStage::DealPass | DealStage::PickUpHands, _)) => 0.0,
            Some((DealStage::ParkDeckAndRevealSlots, t)) => ease_in_out_cubic(t),
            None => 1.0,
        }
    }

    /// Computes the live deck position and scale:
    /// - Hidden during `Shuffle` (when the `CardAnimation` cards represent the deck)
    /// - Compact `DEAL_SCALE` at the dealer during `DealPass` and `PickUpHands`
    /// - Glides from dealer to resting spot while lerping `scale` from `DEAL_SCALE` -> `1.0`
    pub fn deck_pose(&self) -> DeckPoseData {
        if !self.has_active_table {
            return DeckPoseData {
                visible: false,
                x_norm: REST_DECK_X_NORM,
                y_norm: REST_DECK_Y_NORM,
                scale: 1.0,
            };
        }

        let (dx, dy) = self.dealer_deck_pos();
        match self.timeline.current() {
            Some((DealStage::Shuffle, _)) => DeckPoseData {
                visible: false,
                x_norm: dx,
                y_norm: dy,
                scale: DEAL_SCALE,
            },
            Some((DealStage::DealPass | DealStage::PickUpHands, _)) => DeckPoseData {
                visible: true,
                x_norm: dx,
                y_norm: dy,
                scale: DEAL_SCALE,
            },
            Some((DealStage::ParkDeckAndRevealSlots, t)) => {
                let eased = ease_in_out_cubic(t);
                DeckPoseData {
                    visible: true,
                    x_norm: lerp(dx, REST_DECK_X_NORM, eased),
                    y_norm: lerp(dy, REST_DECK_Y_NORM, eased),
                    scale: lerp(DEAL_SCALE, 1.0, eased),
                }
            }
            None => DeckPoseData {
                visible: true,
                x_norm: REST_DECK_X_NORM,
                y_norm: REST_DECK_Y_NORM,
                scale: 1.0,
            },
        }
    }

    /// Computes all currently visible shuffle/dealt/picking-up cards on the felt.
    pub fn dealing_cards(&self) -> Vec<DealingCardData> {
        let Some((stage, stage_t)) = self.timeline.current() else {
            return Vec::new();
        };
        let (dx, dy) = self.dealer_deck_pos();

        match *stage {
            DealStage::Shuffle => {
                let Some(anim) = self.shuffle_anim.as_ref() else {
                    return Vec::new();
                };
                let anim_elapsed = stage_t * anim.duration_secs();

                let (pos_scale_x, pos_scale_y, offset_x, offset_y) = match self.shuffle_style {
                    ShuffleStyle::Riffle | ShuffleStyle::QuickCut => (0.55, 0.55, dx, dy),
                    ShuffleStyle::CasinoWash | ShuffleStyle::Grand => {
                        let carry_t = ease_in_out_cubic(segment(stage_t, 0.86, 1.0));
                        (0.92, 0.88, lerp(0.0, dx, carry_t), lerp(0.0, dy, carry_t))
                    }
                    ShuffleStyle::Off => return Vec::new(),
                };

                (0..anim.card_count())
                    .map(|idx| {
                        let tr = anim.sample(idx, anim_elapsed);
                        DealingCardData {
                            x_norm: (tr.x / 430.0) * pos_scale_x + offset_x,
                            y_norm: (tr.y / 200.0) * pos_scale_y + offset_y,
                            rotation_deg: tr.rotation_deg,
                            scale: tr.scale * DEAL_SCALE,
                            opacity: tr.opacity,
                        }
                    })
                    .collect()
            }
            DealStage::DealPass => {
                let elapsed = stage_t * self.deal_total_secs;
                let mut cards = Vec::with_capacity(self.assignments.len());

                for a in &self.assignments {
                    if elapsed < a.launch_time {
                        continue;
                    }
                    let flight_t =
                        segment(elapsed, a.launch_time, a.launch_time + DEAL_CARD_FLIGHT_SECS);
                    let eased = ease_out_cubic(flight_t);
                    let (lx, ly) = self.seat_landing_pos(a.seat, a.card_slot);

                    let x_norm = lerp(dx, lx, eased);
                    let y_norm = lerp(dy, ly, eased) - arch(flight_t) * 0.06;

                    let vx = (lx - dx) * 430.0;
                    let vy = (ly - dy) * 200.0;
                    let travel_deg = if vx.abs() + vy.abs() > 1.0 {
                        vy.atan2(vx).to_degrees() + 90.0
                    } else {
                        0.0
                    };
                    let fan_deg = if a.card_slot == 0 { -8.0 } else { 8.0 };
                    let settle_t = segment(flight_t, 0.72, 1.0);
                    let rotation_deg = lerp(travel_deg, travel_deg + fan_deg, settle_t);

                    cards.push(DealingCardData {
                        x_norm,
                        y_norm,
                        rotation_deg,
                        scale: DEAL_SCALE,
                        opacity: 1.0,
                    });
                }
                cards
            }
            DealStage::PickUpHands => {
                let eased = ease_in_out_cubic(stage_t);
                let mut cards = Vec::with_capacity(self.assignments.len());

                for a in &self.assignments {
                    let (lx, ly) = self.seat_landing_pos(a.seat, a.card_slot);
                    let (ox, oy) = seat_orbit(a.seat, self.seat_count);

                    let is_viewer = self.viewer_seat == Some(a.seat);
                    let (end_x, end_y, end_scale) = if is_viewer {
                        let dock_x = if a.card_slot == 0 { -0.08 } else { 0.08 };
                        (dock_x, 1.52, 1.22)
                    } else {
                        (ox * 1.15, oy * 1.24, 0.36)
                    };

                    let fan_deg = if a.card_slot == 0 { -8.0 } else { 8.0 };
                    // Keep the viewer's cards fully opaque all the way into the bottom hole dock
                    // so they hand off seamlessly on the exact frame `PickUpHands` ends.
                    let opacity = if is_viewer {
                        1.0
                    } else {
                        1.0 - segment(stage_t, 0.68, 1.0)
                    };

                    cards.push(DealingCardData {
                        x_norm: lerp(lx, end_x, eased),
                        y_norm: lerp(ly, end_y, eased) - arch(stage_t) * 0.08,
                        rotation_deg: fan_deg,
                        scale: lerp(DEAL_SCALE, end_scale, eased),
                        opacity,
                    });
                }
                cards
            }
            DealStage::ParkDeckAndRevealSlots => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingBoardCard {
    slot_index: usize,
    card: Card,
    launch_time: f32,
}

/// Animates newly dealt community cards (Flop, Turn, River) flying from the top of
/// the resting deck to their board slots and flipping face-up mid-flight.
#[derive(Debug, Default, Clone)]
pub struct BoardRevealSequencer {
    pending: Vec<PendingBoardCard>,
    elapsed: f32,
    total_duration: f32,
    landed_count: usize,
    launched_sound_count: usize,
    pending_sounds: Vec<SoundCue>,
}

impl BoardRevealSequencer {
    pub fn clear(&mut self) {
        self.pending.clear();
        self.elapsed = 0.0;
        self.total_duration = 0.0;
        self.landed_count = 0;
        self.launched_sound_count = 0;
        self.pending_sounds.clear();
    }

    pub fn drain_sounds(&mut self) -> Vec<SoundCue> {
        std::mem::take(&mut self.pending_sounds)
    }

    /// Queues a newly dealt street's cards starting at `start_slot` (`0` for Flop, `3` for Turn, `4` for River).
    pub fn enqueue_street(&mut self, start_slot: usize, cards: &[Card]) {
        if cards.is_empty() {
            return;
        }
        let base_launch = if self.is_active() {
            self.total_duration + BOARD_STREET_GAP_SECS
        } else {
            self.pending.clear();
            self.elapsed = 0.0;
            self.total_duration = 0.0;
            self.launched_sound_count = 0;
            0.0
        };

        for (i, &card) in cards.iter().enumerate() {
            let launch_time = base_launch + i as f32 * BOARD_CARD_STAGGER_SECS;
            self.pending.push(PendingBoardCard {
                slot_index: start_slot + i,
                card,
                launch_time,
            });
            self.total_duration = self.total_duration.max(launch_time + BOARD_CARD_FLIGHT_SECS);
        }

        // Fire the first card's deal sound immediately if it launches at t = 0.
        while self.launched_sound_count < self.pending.len()
            && self.elapsed >= self.pending[self.launched_sound_count].launch_time
        {
            self.pending_sounds.push(SoundCue::CardDeal);
            self.launched_sound_count += 1;
        }
    }

    pub fn is_active(&self) -> bool {
        !self.pending.is_empty() && self.elapsed < self.total_duration
    }

    /// Number of board slots that have finished flying and should be shown on the static board.
    pub fn visible_board_count(&self, engine_board_len: usize) -> usize {
        if !self.is_active() {
            engine_board_len
        } else {
            self.landed_count.min(engine_board_len)
        }
    }

    /// Advances the board reveal by `dt_secs`.
    /// Returns `(still_running, landed_count_changed)`.
    pub fn tick(&mut self, dt_secs: f32) -> (bool, bool) {
        if !self.is_active() {
            return (false, false);
        }
        let prev_landed = self.landed_count;
        self.elapsed += dt_secs;

        while self.launched_sound_count < self.pending.len()
            && self.elapsed >= self.pending[self.launched_sound_count].launch_time
        {
            self.pending_sounds.push(SoundCue::CardDeal);
            self.launched_sound_count += 1;
        }

        let mut max_landed = self.landed_count;
        for item in &self.pending {
            if self.elapsed >= item.launch_time + BOARD_CARD_FLIGHT_SECS {
                max_landed = max_landed.max(item.slot_index + 1);
            }
        }
        self.landed_count = max_landed;

        if self.landed_count > prev_landed {
            for _ in prev_landed..self.landed_count {
                self.pending_sounds.push(SoundCue::CardFlip);
            }
        }

        let still_running = self.elapsed < self.total_duration;
        if !still_running {
            self.pending.clear();
            self.launched_sound_count = 0;
        }
        (still_running, self.landed_count != prev_landed || !still_running)
    }

    /// Immediately lands all in-flight board cards.
    pub fn finish_immediately(&mut self) {
        for item in &self.pending {
            self.landed_count = self.landed_count.max(item.slot_index + 1);
        }
        self.elapsed = self.total_duration;
        self.pending.clear();
    }

    /// Returns all community cards currently flying from the deck to their board slot.
    pub fn flying_cards(&self) -> Vec<BoardRevealCardData> {
        if !self.is_active() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for item in &self.pending {
            if self.elapsed < item.launch_time
                || self.elapsed >= item.launch_time + BOARD_CARD_FLIGHT_SECS
            {
                continue;
            }
            let t = segment(
                self.elapsed,
                item.launch_time,
                item.launch_time + BOARD_CARD_FLIGHT_SECS,
            );
            let eased = ease_out_cubic(t);
            // Stay face-down during flight so the board slot performs a single clean flip on landing.
            out.push(BoardRevealCardData {
                slot_index: item.slot_index as i32,
                card: card_to_slint(item.card, false, true),
                progress: eased,
                arc_lift: arch(eased),
                rotation_deg: lerp(-12.0, 0.0, eased),
            });
        }
        out
    }
}

/// Builds the felt markers (`D`, `SB`, `BB`) positioned cleanly next to their seats.
/// In heads-up (when `dealer == sb_seat`), offsets `D` and `SB` side-by-side.
pub fn build_table_markers(
    dealer: usize,
    sb_seat: Option<usize>,
    bb_seat: Option<usize>,
    seat_count: usize,
) -> Vec<TableMarkerData> {
    if seat_count == 0 {
        return Vec::new();
    }
    let mut markers = Vec::with_capacity(3);
    let dealer_shares_sb = sb_seat == Some(dealer);

    let (d_ox, d_oy) = seat_orbit(dealer, seat_count);
    markers.push(TableMarkerData {
        label: SharedString::from("D"),
        kind: 0,
        orbit_x: d_ox,
        orbit_y: d_oy,
        tangent_offset_px: if dealer_shares_sb { -15.0 } else { 0.0 },
    });

    if let Some(sb) = sb_seat {
        let (ox, oy) = seat_orbit(sb, seat_count);
        markers.push(TableMarkerData {
            label: SharedString::from("SB"),
            kind: 1,
            orbit_x: ox,
            orbit_y: oy,
            tangent_offset_px: if dealer_shares_sb { 15.0 } else { 0.0 },
        });
    }

    if let Some(bb) = bb_seat {
        let (ox, oy) = seat_orbit(bb, seat_count);
        markers.push(TableMarkerData {
            label: SharedString::from("BB"),
            kind: 2,
            orbit_x: ox,
            orbit_y: oy,
            tangent_offset_px: 0.0,
        });
    }

    markers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deal_intro_riffle_reuses_animation_viewer_shuffle_then_deals_and_parks() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 2, 0], 3, Some(0), ShuffleStyle::Riffle);

        assert!(intro.is_active());
        // During Riffle shuffle: 24 CardAnimation cards render at DEAL_SCALE, slots hidden.
        assert!(intro.tick(0.25));
        assert!(!intro.deck_pose().visible);
        assert_eq!(intro.board_slots_opacity(), 0.0);
        assert_eq!(intro.dealing_cards().len(), 24);

        // Advance past riffle into deal pass: deck is visible at DEAL_SCALE, slots still hidden.
        assert!(intro.tick(2.2));
        assert!(intro.deck_pose().visible);
        assert_eq!(intro.deck_pose().scale, DEAL_SCALE);
        assert_eq!(intro.board_slots_opacity(), 0.0);
        assert!(!intro.hands_picked_up());

        // Advance through deal and pickup into ParkDeckAndRevealSlots:
        // hands are already picked up (hole dock visible) while deck is still parking.
        while intro.is_active() && !intro.hands_picked_up() {
            intro.tick(0.05);
        }
        assert!(intro.hands_picked_up());
        assert!(intro.is_active(), "deck should still be parking after hands are picked up");

        // Finish parking -> deck parked at 1.0 scale, slots faded in.
        intro.tick(2.0);
        assert!(!intro.is_active());
        assert!(intro.hands_picked_up());
        assert!(intro.dealing_cards().is_empty());
        assert_eq!(intro.deck_pose().x_norm, REST_DECK_X_NORM);
        assert_eq!(intro.deck_pose().scale, 1.0);
        assert_eq!(intro.board_slots_opacity(), 1.0);
    }

    #[test]
    fn speed_up_on_click_accelerates_then_finishes() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 0], 2, Some(0), ShuffleStyle::Riffle);

        assert!(intro.is_active());
        assert!(intro.speed_up_on_click());
        assert!(intro.is_active());
        assert!(intro.speed_up_on_click());
        assert!(!intro.is_active());
    }

    #[test]
    fn quick_cut_and_casino_wash_reuse_catalog_animations() {
        for style in [ShuffleStyle::QuickCut, ShuffleStyle::CasinoWash] {
            let mut intro = DealIntroSequencer::default();
            intro.start(0, &[1, 0], 2, Some(0), style);
            assert!(intro.is_active());
            assert!(intro.tick(0.3));
            assert!(!intro.deck_pose().visible);
            assert_eq!(intro.dealing_cards().len(), 24);
        }
    }

    #[test]
    fn grand_shuffle_renders_cards_then_deals() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 0], 2, Some(0), ShuffleStyle::Grand);

        assert!(intro.is_active());
        assert!(intro.tick(0.5));
        assert!(!intro.deck_pose().visible);
        assert_eq!(intro.dealing_cards().len(), 24);
    }

    #[test]
    fn shuffle_off_skips_shuffle_stage() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 0], 2, Some(0), ShuffleStyle::Off);

        assert!(intro.is_active());
        assert!(intro.tick(0.05));
        assert!(intro.deck_pose().visible);
        assert!(!intro.dealing_cards().is_empty());
    }

    #[test]
    fn board_reveal_flies_from_deck_flips_mid_flight_and_lands() {
        use poker_engine::{Rank, Suit};
        let mut rev = BoardRevealSequencer::default();
        let flop = [
            Card::new(Rank::Ace, Suit::Spades),
            Card::new(Rank::King, Suit::Hearts),
            Card::new(Rank::Queen, Suit::Diamonds),
        ];
        rev.enqueue_street(0, &flop);
        assert!(rev.is_active());
        assert_eq!(rev.visible_board_count(3), 0);

        // Early in flight: card 0 is still face-down leaving the deck.
        rev.tick(0.05);
        let early = rev.flying_cards();
        assert_eq!(early.len(), 1);
        assert!(!early[0].card.face_up);

        // Mid-flight: card stays face-down until it lands on the slot (which flips it once).
        rev.tick(0.20);
        let mid = rev.flying_cards();
        assert!(!mid[0].card.face_up);

        // Finish all 3 cards.
        let (still_running, changed) = rev.tick(2.0);
        assert!(!still_running);
        assert!(changed);
        assert_eq!(rev.visible_board_count(3), 3);
        assert!(rev.flying_cards().is_empty());
    }

    #[test]
    fn table_markers_offset_dealer_and_sb_in_heads_up() {
        let hu = build_table_markers(0, Some(0), Some(1), 2);
        assert_eq!(hu.len(), 3);
        assert_eq!(hu[0].label.as_str(), "D");
        assert_eq!(hu[1].label.as_str(), "SB");
        assert_eq!(hu[2].label.as_str(), "BB");
        assert_ne!(hu[0].tangent_offset_px, hu[1].tangent_offset_px);

        let three_way = build_table_markers(0, Some(1), Some(2), 3);
        assert_eq!(three_way[0].tangent_offset_px, 0.0);
        assert_eq!(three_way[1].tangent_offset_px, 0.0);
    }

    #[test]
    fn deal_intro_and_board_reveal_emit_expected_sound_cues() {
        use poker_engine::{Rank, Suit};

        // CasinoWash emits trajectory ShuffleSweep cues, 6 CardDeal cues, and CardPickup.
        let mut wash = DealIntroSequencer::default();
        wash.start(0, &[1, 2, 0], 3, Some(0), ShuffleStyle::CasinoWash);
        let mut cues = wash.drain_sounds();
        while wash.is_active() {
            wash.tick(0.05);
            cues.extend(wash.drain_sounds());
        }
        assert_eq!(cues.first(), Some(&SoundCue::ShuffleSweep));
        assert!(
            cues.iter().filter(|&&c| c == SoundCue::ShuffleSweep).count() >= 4,
            "CasinoWash should emit multiple trajectory ShuffleSweep cues"
        );
        assert_eq!(
            cues.iter().filter(|&&c| c == SoundCue::CardDeal).count(),
            6,
            "3 players x 2 hole cards should emit 6 CardDeal cues"
        );
        assert!(cues.contains(&SoundCue::CardPickup));

        // Riffle emits 2 ShuffleRiffle bursts followed by a CardFlip settle snap.
        let mut riffle = DealIntroSequencer::default();
        riffle.start(0, &[1, 0], 2, Some(0), ShuffleStyle::Riffle);
        let mut riffle_cues = riffle.drain_sounds();
        while riffle.is_active() {
            riffle.tick(0.05);
            riffle_cues.extend(riffle.drain_sounds());
        }
        assert_eq!(
            riffle_cues
                .iter()
                .filter(|&&c| c == SoundCue::ShuffleRiffle)
                .count(),
            2
        );
        assert!(riffle_cues.contains(&SoundCue::CardFlip));

        let mut cut = DealIntroSequencer::default();
        cut.start(0, &[1, 0], 2, Some(0), ShuffleStyle::QuickCut);
        let mut cut_cues = cut.drain_sounds();
        while cut.is_active() {
            cut.tick(0.05);
            cut_cues.extend(cut.drain_sounds());
        }
        assert_eq!(cut_cues.first(), Some(&SoundCue::ShuffleSweep));
        assert!(cut_cues.contains(&SoundCue::CardFlip));

        let mut rev = BoardRevealSequencer::default();
        let flop = [
            Card::new(Rank::Ace, Suit::Spades),
            Card::new(Rank::King, Suit::Hearts),
            Card::new(Rank::Queen, Suit::Diamonds),
        ];
        rev.enqueue_street(0, &flop);
        let mut board_cues = rev.drain_sounds();
        while rev.is_active() {
            rev.tick(0.05);
            board_cues.extend(rev.drain_sounds());
        }
        assert_eq!(
            board_cues.iter().filter(|&&c| c == SoundCue::CardDeal).count(),
            3
        );
        assert_eq!(
            board_cues.iter().filter(|&&c| c == SoundCue::CardFlip).count(),
            3
        );
    }
}
