use super::easing::{arch, ease_in_out_cubic, lerp, segment};
use super::{CardAnimation, CardTransform};

const DECK_VISUAL_CARDS: usize = 24;
const TOTAL_DURATION: f32 = 1.05;

/// Crisp casino table cut: lifts the top packet off to the side, swings the bottom
/// packet cleanly underneath, and squares the swapped deck back into a neat stack.
pub struct QuickCutAnimation {
    card_count: usize,
}

impl Default for QuickCutAnimation {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickCutAnimation {
    pub fn new() -> Self {
        Self {
            card_count: DECK_VISUAL_CARDS,
        }
    }

    fn stack_pose(&self, stack_slot: usize) -> (f32, f32) {
        let i = stack_slot as f32;
        let center = self.card_count as f32 * 0.5;
        ((i - center) * 0.14, -(i - center) * 0.42)
    }
}

impl CardAnimation for QuickCutAnimation {
    fn id(&self) -> &'static str {
        "quick-cut"
    }

    fn name(&self) -> &'static str {
        "Quick Cut"
    }

    fn description(&self) -> &'static str {
        "Crisp casino table cut that swings the top and bottom halves past each other."
    }

    fn duration_secs(&self) -> f32 {
        TOTAL_DURATION
    }

    fn card_count(&self) -> usize {
        self.card_count
    }

    fn sample(&self, card_index: usize, elapsed_secs: f32) -> CardTransform {
        let half = self.card_count / 2;
        let is_top_half = card_index >= half;
        let (start_x, start_y) = self.stack_pose(card_index);

        // After the cut, top and bottom halves swap stack order.
        let end_slot = if is_top_half {
            card_index - half
        } else {
            card_index + half
        };
        let (end_x, end_y) = self.stack_pose(end_slot);

        let side = if is_top_half { 1.0_f32 } else { -1.0_f32 };
        let split_x = start_x + side * 66.0;
        let split_y = start_y + if is_top_half { -22.0 } else { 14.0 };
        let split_rot = side * 9.0;

        // Phase 1: Lift & separate packets (0.00s .. 0.34s)
        if elapsed_secs < 0.34 {
            let t = ease_in_out_cubic(segment(elapsed_secs, 0.0, 0.34));
            return CardTransform {
                x: lerp(start_x, split_x, t),
                y: lerp(start_y, split_y, t) - arch(t) * 10.0,
                rotation_deg: lerp(0.0, split_rot, t),
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Phase 2: Cross-over swap (0.34s .. 0.78s)
        if elapsed_secs < 0.78 {
            let t = ease_in_out_cubic(segment(elapsed_secs, 0.34, 0.78));
            let arc_dir = if is_top_half { -26.0 } else { 16.0 };
            return CardTransform {
                x: lerp(split_x, end_x, t),
                y: lerp(split_y, end_y, t) + arch(t) * arc_dir,
                rotation_deg: lerp(split_rot, -side * 3.0, t),
                scale: 1.0 + arch(t) * if is_top_half { 0.04 } else { -0.02 },
                opacity: 1.0,
                face_up: false,
            };
        }

        // Phase 3: Square up neatly (0.78s .. 1.05s)
        let t = ease_in_out_cubic(segment(elapsed_secs, 0.78, TOTAL_DURATION));
        CardTransform {
            x: end_x,
            y: end_y,
            rotation_deg: lerp(-side * 3.0, 0.0, t),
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
    fn quick_cut_separates_packets_and_squares_cleanly() {
        let anim = QuickCutAnimation::new();
        assert_eq!(anim.card_count(), 24);

        let top_start = anim.sample(20, 0.0);
        let top_mid = anim.sample(20, 0.33);
        let bot_mid = anim.sample(3, 0.33);
        let top_end = anim.sample(20, anim.duration_secs());

        assert!(top_mid.x > 40.0);
        assert!(bot_mid.x < -40.0);
        assert!(top_start.rotation_deg.abs() < 0.01);
        assert!(top_end.rotation_deg.abs() < 0.01);
        assert!(top_end.x.abs() < 4.0);
    }
}
