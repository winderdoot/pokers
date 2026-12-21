use std::f32::consts::TAU;

use super::easing::{arch, ease_in_out_cubic, ease_out_cubic, lerp, segment};
use super::{CardAnimation, CardTransform};
use crate::audio::SoundCue;

const DECK_VISUAL_CARDS: usize = 24;
const TOTAL_DURATION: f32 = 2.15;

const WASH_SOUND_CUES: &[(f32, SoundCue)] = &[
    (0.00, SoundCue::ShuffleSweep),
    (0.50, SoundCue::ShuffleSweep),
    (0.95, SoundCue::ShuffleSweep),
    (1.38, SoundCue::ShuffleSweep),
    (1.76, SoundCue::CardFlip),
];

/// Classic poker-room "wash" scramble: fans cards outward into a loose circular
/// scatter on the felt, swirls inner and outer rings in opposite directions,
/// and sweeps everything cleanly back into a squared stack.
pub struct CasinoWashAnimation {
    card_count: usize,
}

impl Default for CasinoWashAnimation {
    fn default() -> Self {
        Self::new()
    }
}

impl CasinoWashAnimation {
    pub fn new() -> Self {
        Self {
            card_count: DECK_VISUAL_CARDS,
        }
    }

    fn stack_pose(&self, card_index: usize) -> (f32, f32) {
        let i = card_index as f32;
        let center = self.card_count as f32 * 0.5;
        ((i - center) * 0.14, -(i - center) * 0.42)
    }

    /// Deterministic polar orbit parameters `(base_angle, rx, ry, dir, tilt)` per card.
    fn wash_params(&self, card_index: usize) -> (f32, f32, f32, f32, f32) {
        let is_outer = card_index.is_multiple_of(2);
        let ring_idx = (card_index / 2) as f32;
        let ring_count = (self.card_count / 2) as f32;
        let base_angle = (ring_idx / ring_count) * TAU + if is_outer { 0.0 } else { 0.28 };

        // Slight deterministic radius jitter so the wash feels organic rather than mechanical
        let jitter = ((card_index * 7 + 3) % 5) as f32 * 0.06 - 0.12;
        let (rx, ry, dir) = if is_outer {
            (188.0 * (1.0 + jitter), 94.0 * (1.0 + jitter), 1.0_f32)
        } else {
            (108.0 * (1.0 - jitter), 54.0 * (1.0 - jitter), -1.0_f32)
        };
        let tilt = (((card_index * 13 + 5) % 11) as f32 - 5.0) * 14.0;
        (base_angle, rx, ry, dir, tilt)
    }
}

impl CardAnimation for CasinoWashAnimation {
    fn id(&self) -> &'static str {
        "casino-wash"
    }

    fn name(&self) -> &'static str {
        "Casino Wash"
    }

    fn description(&self) -> &'static str {
        "Classic poker-room felt wash: scatters cards into counter-rotating swirls, then sweeps them back."
    }

    fn duration_secs(&self) -> f32 {
        TOTAL_DURATION
    }

    fn card_count(&self) -> usize {
        self.card_count
    }

    fn sound_cues(&self) -> &'static [(f32, SoundCue)] {
        WASH_SOUND_CUES
    }

    fn sample(&self, card_index: usize, elapsed_secs: f32) -> CardTransform {
        let (base_x, base_y) = self.stack_pose(card_index);
        let (base_angle, rx, ry, dir, tilt) = self.wash_params(card_index);

        let scatter_x = base_angle.cos() * rx;
        let scatter_y = base_angle.sin() * ry;

        // Phase 1: Scatter outward onto the felt (0.00s .. 0.55s)
        if elapsed_secs < 0.55 {
            let t = ease_out_cubic(segment(elapsed_secs, 0.0, 0.55));
            return CardTransform {
                x: lerp(base_x, scatter_x, t),
                y: lerp(base_y, scatter_y, t) - arch(t) * 14.0,
                rotation_deg: lerp(0.0, tilt, t),
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Phase 2: Counter-rotating felt wash swirl (0.55s .. 1.50s)
        let sweep_angle = dir * TAU * 0.42;
        if elapsed_secs < 1.50 {
            let t = ease_in_out_cubic(segment(elapsed_secs, 0.55, 1.50));
            let angle = base_angle + sweep_angle * t;
            let breathe = 1.0 + arch(t) * 0.12;
            return CardTransform {
                x: angle.cos() * rx * breathe,
                y: angle.sin() * ry * breathe,
                rotation_deg: tilt + dir * 135.0 * t,
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Phase 3: Sweep back inward & square stack (1.50s .. 1.96s), then hold neatly squared (1.96s .. 2.15s)
        if elapsed_secs >= 1.96 {
            return CardTransform {
                x: base_x,
                y: base_y,
                rotation_deg: 0.0,
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        let t = ease_in_out_cubic(segment(elapsed_secs, 1.50, 1.96));
        let end_angle = base_angle + sweep_angle;
        let end_x = end_angle.cos() * rx;
        let end_y = end_angle.sin() * ry;
        let end_rot = tilt + dir * 135.0;

        CardTransform {
            x: lerp(end_x, base_x, t),
            y: lerp(end_y, base_y, t) - arch(t) * 18.0,
            rotation_deg: lerp(end_rot, 0.0, t),
            scale: 1.0,
            opacity: 1.0,
            face_up: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn casino_wash_scatters_and_returns_to_squared_stack() {
        let anim = CasinoWashAnimation::new();
        assert_eq!(anim.card_count(), 24);

        let start = anim.sample(0, 0.0);
        let mid = anim.sample(0, 1.0);
        let end = anim.sample(0, anim.duration_secs());

        assert!(start.x.abs() < 4.0);
        assert!(mid.x.hypot(mid.y) > 70.0, "cards should spread across the felt");
        assert!((end.x - start.x).abs() < 0.1);
        assert!((end.y - start.y).abs() < 0.1);
        assert!(end.rotation_deg.abs() < 0.01);
    }
}
