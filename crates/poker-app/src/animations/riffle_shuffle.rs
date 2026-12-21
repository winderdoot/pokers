use super::easing::{arch, ease_in_out_cubic, ease_out_cubic, lerp, segment};
use super::{CardAnimation, CardTransform};
use crate::audio::SoundCue;

const DECK_VISUAL_CARDS: usize = 24;
const PASS_DURATION: f32 = 1.35;
const PASS_COUNT: usize = 2;

/// Two riffle bursts synced to each pass's interleave (0.32s, 1.67s), followed by a crisp
/// card-place settle snap on the final bridge square-up (2.34s out of 2.70s) so it never bleeds.
const RIFFLE_SOUND_CUES: &[(f32, SoundCue)] = &[
    (0.32, SoundCue::ShuffleRiffle),
    (PASS_DURATION + 0.32, SoundCue::ShuffleRiffle),
    (PASS_DURATION + 0.99, SoundCue::CardFlip),
];

/// Two-pass casino riffle shuffle: splits the deck into left/right packets,
/// interleaves cards in staggered arcs, and squares the deck back into a stack.
pub struct RiffleShuffleAnimation {
    card_count: usize,
}

impl Default for RiffleShuffleAnimation {
    fn default() -> Self {
        Self::new()
    }
}

impl RiffleShuffleAnimation {
    pub fn new() -> Self {
        Self {
            card_count: DECK_VISUAL_CARDS,
        }
    }

    fn stack_pose(&self, card_index: usize) -> (f32, f32) {
        let i = card_index as f32;
        let center_offset = self.card_count as f32 * 0.5;
        let x = (i - center_offset) * 0.14;
        let y = -(i - center_offset) * 0.42;
        (x, y)
    }

    fn sample_pass(&self, card_index: usize, pass_elapsed: f32, pass_idx: usize) -> CardTransform {
        let half = self.card_count / 2;
        let is_right = if pass_idx.is_multiple_of(2) {
            card_index >= half
        } else {
            card_index < half
        };
        let side = if is_right { 1.0_f32 } else { -1.0_f32 };
        let order_in_half = if is_right {
            if pass_idx.is_multiple_of(2) {
                card_index - half
            } else {
                card_index
            }
        } else if pass_idx.is_multiple_of(2) {
            card_index
        } else {
            card_index - half
        };
        let half_frac = order_in_half as f32 / (half.max(1) as f32);

        let (base_x, base_y) = self.stack_pose(card_index);
        let split_x = side * 78.0 + (order_in_half as f32) * 0.18 * side;
        let split_y = -(order_in_half as f32) * 0.65;
        let split_rot = side * 7.5;

        // Interleave destination (overlapped bridge in center)
        let interleave_x = side * 14.0 + base_x * 0.5;
        let interleave_y = -(order_in_half as f32 * 2.0 + if is_right { 1.0 } else { 0.0 }) * 0.42
            + (self.card_count as f32 * 0.21);
        let interleave_rot = side * 2.5;

        // Phase 1: Split into two packets (0.00s .. 0.32s)
        if pass_elapsed < 0.32 {
            let t = ease_in_out_cubic(segment(pass_elapsed, 0.0, 0.32));
            return CardTransform {
                x: lerp(base_x, split_x, t),
                y: lerp(base_y, split_y, t) - arch(t) * 6.0,
                rotation_deg: lerp(0.0, split_rot, t),
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Phase 2: Staggered riffle interleave (0.32s .. 0.96s)
        if pass_elapsed < 0.96 {
            let card_start = 0.32 + half_frac * 0.34 + if is_right { 0.025 } else { 0.0 };
            let card_end = (card_start + 0.26).min(0.96);
            let t = ease_out_cubic(segment(pass_elapsed, card_start, card_end));
            let lift = arch(t) * (22.0 + half_frac * 8.0);
            let tilt_kick = arch(t) * (-side * 10.0);

            return CardTransform {
                x: lerp(split_x, interleave_x, t),
                y: lerp(split_y, interleave_y, t) - lift,
                rotation_deg: lerp(split_rot, interleave_rot, t) + tilt_kick,
                scale: 1.0 + arch(t) * 0.04,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Phase 3: Bridge push & square the deck (0.96s .. 1.35s)
        let t = ease_in_out_cubic(segment(pass_elapsed, 0.96, 1.28));
        CardTransform {
            x: lerp(interleave_x, base_x, t),
            y: lerp(interleave_y, base_y, t) - arch(t) * 4.0,
            rotation_deg: lerp(interleave_rot, 0.0, t),
            scale: 1.0,
            opacity: 1.0,
            face_up: false,
        }
    }
}

impl CardAnimation for RiffleShuffleAnimation {
    fn id(&self) -> &'static str {
        "riffle-shuffle"
    }

    fn name(&self) -> &'static str {
        "Deck Shuffle"
    }

    fn description(&self) -> &'static str {
        "Two-pass casino riffle shuffle with packet split and interleave."
    }

    fn duration_secs(&self) -> f32 {
        PASS_DURATION * PASS_COUNT as f32
    }

    fn card_count(&self) -> usize {
        self.card_count
    }

    fn sound_cues(&self) -> &'static [(f32, SoundCue)] {
        RIFFLE_SOUND_CUES
    }

    fn sample(&self, card_index: usize, elapsed_secs: f32) -> CardTransform {
        let clamped = elapsed_secs.clamp(0.0, self.duration_secs());
        if clamped <= 0.0 || clamped >= self.duration_secs() {
            let (x, y) = self.stack_pose(card_index);
            return CardTransform {
                x,
                y,
                ..CardTransform::default()
            };
        }

        let pass_idx = ((clamped / PASS_DURATION).floor() as usize).min(PASS_COUNT - 1);
        let pass_elapsed = clamped - (pass_idx as f32 * PASS_DURATION);
        self.sample_pass(card_index, pass_elapsed, pass_idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuffle_starts_and_ends_in_squared_stack() {
        let anim = RiffleShuffleAnimation::new();
        for idx in 0..anim.card_count() {
            let start = anim.sample(idx, 0.0);
            let end = anim.sample(idx, anim.duration_secs());
            assert_eq!(start, end);
            assert_eq!(start.rotation_deg, 0.0);
            assert!(!start.face_up);
        }
    }

    #[test]
    fn shuffle_splits_deck_into_opposite_halves() {
        let anim = RiffleShuffleAnimation::new();
        let left_card = anim.sample(0, 0.31);
        let right_card = anim.sample(anim.card_count() - 1, 0.31);
        assert!(left_card.x < -50.0);
        assert!(right_card.x > 50.0);
    }
}
