use slint::SharedString;

use crate::animations::CardAnimation;
use crate::animations::easing::{arch, ease_in_out_cubic, ease_out_cubic, lerp, segment};
use crate::animations::grand_shuffle::GrandShuffleAnimation;
use crate::animations::timeline::{Stage, StageTimeline};
use crate::models::options::ShuffleStyle;
use crate::models::seat::seat_orbit;
use crate::{DealingCardData, DeckPoseData, TableMarkerData};

const SHUFFLE_RIFFLE_SECS: f32 = 0.95;
const SHUFFLE_CUT_SECS: f32 = 0.65;
const GRAND_SHUFFLE_PLAYBACK_RATE: f32 = 1.65;
const DEAL_CARD_STAGGER_SECS: f32 = 0.14;
const DEAL_CARD_FLIGHT_SECS: f32 = 0.24;
const PICKUP_AND_PARK_SECS: f32 = 0.50;

/// Resting position of the deck directly to the left of the 5 community cards.
pub const REST_DECK_X_NORM: f32 = -0.60;
pub const REST_DECK_Y_NORM: f32 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DealStage {
    ShuffleAtDealer,
    DealPass,
    PickUpAndParkDeck,
}

#[derive(Debug, Clone, Copy)]
struct DealAssignment {
    seat: usize,
    card_slot: usize, // 0 or 1
    launch_time: f32,
}

/// Pure-Rust sequencer for the start-of-hand choreography:
/// 1. Shuffle deck (`Riffle`, `Cut`, `Grand`, or skipped if `Off`)
/// 2. Deal 2 clockwise rounds from the dealer, rotating each card toward its player
/// 3. Pick up hands into portraits / bottom hole dock while parking the deck beside the board
#[derive(Default)]
pub struct DealIntroSequencer {
    timeline: StageTimeline<DealStage>,
    dealer_seat: usize,
    seat_count: usize,
    viewer_seat: Option<usize>,
    shuffle_style: ShuffleStyle,
    grand_shuffle: Option<GrandShuffleAnimation>,
    assignments: Vec<DealAssignment>,
    deal_total_secs: f32,
    speed_multiplier: f32,
    has_active_table: bool,
}

impl DealIntroSequencer {
    pub fn clear(&mut self) {
        self.timeline.clear();
        self.assignments.clear();
        self.grand_shuffle = None;
        self.speed_multiplier = 1.0;
        self.has_active_table = false;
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
        self.grand_shuffle = None;

        let mut stages = Vec::new();
        match shuffle_style {
            ShuffleStyle::Riffle => {
                stages.push(Stage::timed(DealStage::ShuffleAtDealer, SHUFFLE_RIFFLE_SECS));
            }
            ShuffleStyle::Cut => {
                stages.push(Stage::timed(DealStage::ShuffleAtDealer, SHUFFLE_CUT_SECS));
            }
            ShuffleStyle::Grand => {
                let anim = GrandShuffleAnimation::new();
                let dur = anim.duration_secs() / GRAND_SHUFFLE_PLAYBACK_RATE;
                self.grand_shuffle = Some(anim);
                stages.push(Stage::timed(DealStage::ShuffleAtDealer, dur));
            }
            ShuffleStyle::Off => {}
        }
        if !self.assignments.is_empty() {
            stages.push(Stage::timed(DealStage::DealPass, deal_total_secs));
            stages.push(Stage::timed(DealStage::PickUpAndParkDeck, PICKUP_AND_PARK_SECS));
        }

        self.timeline = StageTimeline::from_stages(stages);
    }

    /// Returns `true` while the start-of-hand shuffle/deal/pickup animation is still playing.
    pub fn is_active(&self) -> bool {
        self.timeline.is_animating()
    }

    /// Advances the intro animation by `dt_secs` (scaled by `speed_multiplier`).
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        self.timeline.tick(dt_secs * self.speed_multiplier)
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
        // Tangent vector perpendicular to orbit radial direction for neat side-by-side fan
        let tx = -oy * 0.032 * fan;
        let ty = ox * 0.055 * fan;
        (ox * 0.78 + tx, oy * 0.70 + ty)
    }

    /// Computes the live deck position and shuffle split state.
    pub fn deck_pose(&self) -> DeckPoseData {
        if !self.has_active_table {
            return DeckPoseData {
                visible: false,
                x_norm: REST_DECK_X_NORM,
                y_norm: REST_DECK_Y_NORM,
                shuffle_split: 0.0,
                shuffle_style: self.shuffle_style.as_i32(),
            };
        }

        let (dx, dy) = self.dealer_deck_pos();
        match self.timeline.current() {
            Some((DealStage::ShuffleAtDealer, t)) => {
                // During Grand Shuffle, individual animated cards represent the entire deck.
                if self.shuffle_style == ShuffleStyle::Grand {
                    return DeckPoseData {
                        visible: false,
                        x_norm: dx,
                        y_norm: dy,
                        shuffle_split: 0.0,
                        shuffle_style: self.shuffle_style.as_i32(),
                    };
                }
                let split = match self.shuffle_style {
                    ShuffleStyle::Riffle => {
                        let pass_t = (t * 2.0).fract();
                        arch(pass_t)
                    }
                    ShuffleStyle::Cut => arch(t),
                    ShuffleStyle::Grand | ShuffleStyle::Off => 0.0,
                };
                DeckPoseData {
                    visible: true,
                    x_norm: dx,
                    y_norm: dy,
                    shuffle_split: split,
                    shuffle_style: self.shuffle_style.as_i32(),
                }
            }
            Some((DealStage::DealPass, _)) => DeckPoseData {
                visible: true,
                x_norm: dx,
                y_norm: dy,
                shuffle_split: 0.0,
                shuffle_style: self.shuffle_style.as_i32(),
            },
            Some((DealStage::PickUpAndParkDeck, t)) => {
                let eased = ease_in_out_cubic(t);
                DeckPoseData {
                    visible: true,
                    x_norm: lerp(dx, REST_DECK_X_NORM, eased),
                    y_norm: lerp(dy, REST_DECK_Y_NORM, eased),
                    shuffle_split: 0.0,
                    shuffle_style: self.shuffle_style.as_i32(),
                }
            }
            None => DeckPoseData {
                visible: true,
                x_norm: REST_DECK_X_NORM,
                y_norm: REST_DECK_Y_NORM,
                shuffle_split: 0.0,
                shuffle_style: self.shuffle_style.as_i32(),
            },
        }
    }

    /// Computes all currently visible dealt/picking-up cards on the felt.
    pub fn dealing_cards(&self) -> Vec<DealingCardData> {
        let Some((stage, stage_t)) = self.timeline.current() else {
            return Vec::new();
        };
        let (dx, dy) = self.dealer_deck_pos();

        match *stage {
            DealStage::ShuffleAtDealer => {
                let Some(grand) = self.grand_shuffle.as_ref() else {
                    return Vec::new();
                };
                let anim_elapsed = stage_t * grand.duration_secs();
                // Smoothly carry the gathered deck from center to the dealer's deck spot at the end.
                let carry_t = ease_in_out_cubic(segment(stage_t, 0.86, 1.0));
                let offset_x = lerp(0.0, dx, carry_t);
                let offset_y = lerp(0.0, dy, carry_t);

                (0..grand.card_count())
                    .map(|idx| {
                        let tr = grand.sample(idx, anim_elapsed);
                        DealingCardData {
                            x_norm: (tr.x / 430.0) * 0.92 + offset_x,
                            y_norm: (tr.y / 200.0) * 0.88 + offset_y,
                            rotation_deg: tr.rotation_deg,
                            scale: tr.scale,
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
                    let flight_t = segment(elapsed, a.launch_time, a.launch_time + DEAL_CARD_FLIGHT_SECS);
                    let eased = ease_out_cubic(flight_t);
                    let (lx, ly) = self.seat_landing_pos(a.seat, a.card_slot);

                    let x_norm = lerp(dx, lx, eased);
                    let y_norm = lerp(dy, ly, eased) - arch(flight_t) * 0.06;

                    // Rotate card along its flight direction toward the player, settling into a slight fan.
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
                        scale: lerp(0.85, 1.0, eased),
                        opacity: 1.0,
                    });
                }
                cards
            }
            DealStage::PickUpAndParkDeck => {
                let eased = ease_in_out_cubic(stage_t);
                let mut cards = Vec::with_capacity(self.assignments.len());

                for a in &self.assignments {
                    let (lx, ly) = self.seat_landing_pos(a.seat, a.card_slot);
                    let (ox, oy) = seat_orbit(a.seat, self.seat_count);

                    let is_viewer = self.viewer_seat == Some(a.seat);
                    let (end_x, end_y, end_scale) = if is_viewer {
                        // Local human player picks up cards down into the bottom hole dock
                        let dock_x = if a.card_slot == 0 { -0.08 } else { 0.08 };
                        (dock_x, 1.52, 1.45)
                    } else {
                        // Opponents pick up cards into their portrait's mini-cards
                        (ox * 1.15, oy * 1.24, 0.62)
                    };

                    let fan_deg = if a.card_slot == 0 { -8.0 } else { 8.0 };
                    let fade_out = 1.0 - segment(stage_t, 0.68, 1.0);

                    cards.push(DealingCardData {
                        x_norm: lerp(lx, end_x, eased),
                        y_norm: lerp(ly, end_y, eased) - arch(stage_t) * 0.08,
                        rotation_deg: fan_deg,
                        scale: lerp(1.0, end_scale, eased),
                        opacity: fade_out,
                    });
                }
                cards
            }
        }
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
    fn deal_intro_shuffles_deals_two_rounds_and_parks_deck() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 2, 0], 3, Some(0), ShuffleStyle::Riffle);

        assert!(intro.is_active());
        // During shuffle: deck is at dealer (seat 0), no cards dealt yet.
        assert!(intro.tick(0.25));
        assert!(intro.deck_pose().visible);
        assert!(intro.deck_pose().shuffle_split > 0.0);
        assert!(intro.dealing_cards().is_empty());

        // Advance past shuffle into deal pass: 6 cards dealt in 2 clockwise rounds.
        assert!(intro.tick(0.80));
        assert!(intro.tick(0.60));
        assert!(!intro.dealing_cards().is_empty());

        // Advance through remaining deal and pickup -> completes and parks deck left of board.
        intro.tick(1.0);
        intro.tick(1.0);
        assert!(!intro.is_active());
        assert!(intro.dealing_cards().is_empty());
        assert_eq!(intro.deck_pose().x_norm, REST_DECK_X_NORM);
    }

    #[test]
    fn speed_up_on_click_accelerates_then_finishes() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 0], 2, Some(0), ShuffleStyle::Cut);

        assert!(intro.is_active());
        // First click speeds up to 3x
        assert!(intro.speed_up_on_click());
        assert!(intro.is_active());
        // Second click finishes immediately
        assert!(intro.speed_up_on_click());
        assert!(!intro.is_active());
    }

    #[test]
    fn grand_shuffle_renders_cards_then_deals() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 0], 2, Some(0), ShuffleStyle::Grand);

        assert!(intro.is_active());
        assert!(intro.tick(0.5));
        // During Grand Shuffle, individual cards are rendered and static deck is hidden.
        assert!(!intro.deck_pose().visible);
        assert_eq!(intro.dealing_cards().len(), 24);
    }

    #[test]
    fn shuffle_off_skips_shuffle_stage() {
        let mut intro = DealIntroSequencer::default();
        intro.start(0, &[1, 0], 2, Some(0), ShuffleStyle::Off);

        assert!(intro.is_active());
        assert!(intro.tick(0.05));
        // Already dealing cards immediately without shuffle stage.
        assert!(!intro.dealing_cards().is_empty());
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
}
