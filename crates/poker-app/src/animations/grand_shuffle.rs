use std::f32::consts::{PI, TAU};

use super::easing::{arch, ease_in_out_cubic, ease_out_cubic, lerp, segment};
use super::{CardAnimation, CardTransform};
use crate::audio::SoundCue;

const CARD_COUNT: usize = 24;
const HALF_COUNT: usize = CARD_COUNT / 2;

const RING_RX: f32 = 255.0;
const RING_RY: f32 = 112.0;

// Timeline boundaries (in seconds)
const T_SPIRAL_END: f32 = 1.65;
const T_RING_SWAP1_END: f32 = 2.35;
const T_RING_SWAP2_END: f32 = 3.05;
const T_ROWS_SPLIT_END: f32 = 3.95;
const T_ROW_SHUFFLE1_END: f32 = 4.65;
const T_ROW_SHUFFLE2_END: f32 = 5.35;
const T_GATHER_END: f32 = 6.05;
const T_CUT_END: f32 = 6.45;
const T_RIFFLE_END: f32 = 7.25;
const T_TOTAL: f32 = 7.55;

const GRAND_SOUND_CUES: &[(f32, SoundCue)] = &[
    // Act 1: Spiral 24 cards out into the circle (`launch_step = 0.055s`) with overlapping shoves
    (0.000, SoundCue::ShuffleSweep),
    (0.055, SoundCue::ShuffleSweep),
    (0.110, SoundCue::ShuffleSweep),
    (0.165, SoundCue::ShuffleSweep),
    (0.220, SoundCue::ShuffleSweep),
    (0.275, SoundCue::ShuffleSweep),
    (0.330, SoundCue::ShuffleSweep),
    (0.385, SoundCue::ShuffleSweep),
    (0.440, SoundCue::ShuffleSweep),
    (0.495, SoundCue::ShuffleSweep),
    (0.550, SoundCue::ShuffleSweep),
    (0.605, SoundCue::ShuffleSweep),
    (0.660, SoundCue::ShuffleSweep),
    (0.715, SoundCue::ShuffleSweep),
    (0.770, SoundCue::ShuffleSweep),
    (0.825, SoundCue::ShuffleSweep),
    (0.880, SoundCue::ShuffleSweep),
    (0.935, SoundCue::ShuffleSweep),
    (0.990, SoundCue::ShuffleSweep),
    (1.045, SoundCue::ShuffleSweep),
    (1.100, SoundCue::ShuffleSweep),
    (1.155, SoundCue::ShuffleSweep),
    (1.210, SoundCue::ShuffleSweep),
    (1.265, SoundCue::ShuffleSweep),
    // Act 2: Two ring-swap waves (3 tightly staggered overlapping card slides each)
    (1.660, SoundCue::ShuffleSlide),
    (1.700, SoundCue::ShuffleSlide),
    (1.745, SoundCue::ShuffleSlide),
    (2.360, SoundCue::ShuffleSlide),
    (2.400, SoundCue::ShuffleSlide),
    (2.445, SoundCue::ShuffleSlide),
    // Split ring into two flowing ribbon rows (3.05..3.95s)
    (3.080, SoundCue::ShuffleSweep),
    (3.480, SoundCue::ShuffleSweep),
    // Act 3: Two in-row swap waves (3 tightly staggered overlapping card slides each)
    (3.960, SoundCue::ShuffleSlide),
    (4.000, SoundCue::ShuffleSlide),
    (4.045, SoundCue::ShuffleSlide),
    (4.660, SoundCue::ShuffleSlide),
    (4.700, SoundCue::ShuffleSlide),
    (4.745, SoundCue::ShuffleSlide),
    // Gather into stack & cut (5.35..6.45s)
    (5.400, SoundCue::ShuffleSweep),
    (6.080, SoundCue::ShuffleSweep),
    // Final stage: single riffle burst & stack square-up (6.45..7.55s)
    (6.500, SoundCue::ShuffleRiffle),
    (7.180, SoundCue::CardFlip),
];

/// Minimal deterministic xorshift64 PRNG (zero extra dependencies, reproducible in tests).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound.max(1)
    }
}

fn circular_dist(a: usize, b: usize, n: usize) -> usize {
    let diff = a.abs_diff(b);
    diff.min(n - diff)
}

/// Builds a permutation of `0..n` where every slot maps to a partner far across the ring.
fn far_ring_swap_map(n: usize, rng: &mut Rng) -> Vec<usize> {
    let half = n / 2;
    let mut partner_for_first_half: Vec<usize> = (0..half).map(|i| i + half).collect();

    // Randomly rewire partners while guaranteeing every pair stays at least 7 slots apart.
    for _ in 0..48 {
        let i = rng.next_usize(half);
        let j = rng.next_usize(half);
        if i == j {
            continue;
        }
        let pi = partner_for_first_half[i];
        let pj = partner_for_first_half[j];
        if circular_dist(i, pj, n) >= 7 && circular_dist(j, pi, n) >= 7 {
            partner_for_first_half.swap(i, j);
        }
    }

    let mut map = vec![0; n];
    for (i, &p) in partner_for_first_half.iter().enumerate() {
        map[i] = p;
        map[p] = i;
    }
    map
}

fn shuffled_indices(len: usize, rng: &mut Rng) -> Vec<usize> {
    let mut v: Vec<usize> = (0..len).collect();
    for i in (1..len).rev() {
        let j = rng.next_usize(i + 1);
        v.swap(i, j);
    }
    v
}

/// Over-the-top multi-act deck shuffle:
/// 1. Spiral out from the deck into an oval ring
/// 2. Two waves of random far-away swaps across the ring
/// 3. Split the ring into two flowing ribbon rows
/// 4. Two waves of random in-row shuffling
/// 5. Gather into one stack, cut near the middle, and perform a casino riffle-bridge flip
pub struct GrandShuffleAnimation {
    ring_slot_1: Vec<usize>,
    ring_slot_2: Vec<usize>,
    row_assign: Vec<(usize, usize)>,      // (row 0|1, initial col 0..12)
    row_col_1: Vec<usize>,                // col after row shuffle wave 1
    row_col_2: Vec<usize>,                // col after row shuffle wave 2
    cut_index: usize,
}

impl Default for GrandShuffleAnimation {
    fn default() -> Self {
        Self::new()
    }
}

impl GrandShuffleAnimation {
    pub fn new() -> Self {
        Self::with_seed(0x5EED_CAFE_1234_ABCD)
    }

    pub fn with_seed(seed: u64) -> Self {
        let mut rng = Rng::new(seed);

        let swap1 = far_ring_swap_map(CARD_COUNT, &mut rng);
        let swap2 = far_ring_swap_map(CARD_COUNT, &mut rng);

        let ring_slot_1: Vec<usize> = (0..CARD_COUNT).map(|i| swap1[i]).collect();
        let ring_slot_2: Vec<usize> = (0..CARD_COUNT).map(|i| swap2[ring_slot_1[i]]).collect();

        // Top half of the ring (slots 0..12) forms row 0; bottom half (slots 12..24) forms row 1.
        let mut row_assign = vec![(0, 0); CARD_COUNT];
        for (card_idx, &slot) in ring_slot_2.iter().enumerate() {
            if slot < HALF_COUNT {
                row_assign[card_idx] = (0, slot);
            } else {
                // Reverse bottom arc so the ribbon peels left-to-right smoothly
                row_assign[card_idx] = (1, CARD_COUNT - 1 - slot);
            }
        }

        let top_perm_1 = shuffled_indices(HALF_COUNT, &mut rng);
        let bot_perm_1 = shuffled_indices(HALF_COUNT, &mut rng);
        let top_perm_2 = shuffled_indices(HALF_COUNT, &mut rng);
        let bot_perm_2 = shuffled_indices(HALF_COUNT, &mut rng);

        let mut row_col_1 = vec![0; CARD_COUNT];
        let mut row_col_2 = vec![0; CARD_COUNT];
        for card_idx in 0..CARD_COUNT {
            let (row, col0) = row_assign[card_idx];
            let col1 = if row == 0 {
                top_perm_1[col0]
            } else {
                bot_perm_1[col0]
            };
            let col2 = if row == 0 {
                top_perm_2[col1]
            } else {
                bot_perm_2[col1]
            };
            row_col_1[card_idx] = col1;
            row_col_2[card_idx] = col2;
        }

        // Cut somewhere near half (10..=14)
        let cut_index = 10 + rng.next_usize(5);

        Self {
            ring_slot_1,
            ring_slot_2,
            row_assign,
            row_col_1,
            row_col_2,
            cut_index,
        }
    }

    fn stack_pose(card_index: usize) -> (f32, f32) {
        let i = card_index as f32;
        let center_offset = CARD_COUNT as f32 * 0.5;
        let x = (i - center_offset) * 0.14;
        let y = -(i - center_offset) * 0.42;
        (x, y)
    }

    fn ring_pose(slot: usize) -> (f32, f32, f32) {
        let angle = -PI + (slot as f32 / CARD_COUNT as f32) * TAU;
        let x = RING_RX * angle.cos();
        let y = RING_RY * angle.sin();
        let rot_deg = angle.to_degrees() + 90.0;
        (x, y, rot_deg)
    }

    fn row_pose(row: usize, col: usize) -> (f32, f32) {
        let frac = col as f32 / (HALF_COUNT - 1) as f32;
        let x = lerp(-264.0, 264.0, frac);
        let y = if row == 0 { -74.0 } else { 74.0 };
        (x, y)
    }

    fn sample_ring_swap(
        from_slot: usize,
        to_slot: usize,
        card_index: usize,
        local_t: f32,
    ) -> CardTransform {
        let (x0, y0, r0) = Self::ring_pose(from_slot);
        let (x1, y1, r1) = Self::ring_pose(to_slot);

        let stagger = (card_index % 6) as f32 * 0.035;
        let t = ease_in_out_cubic(segment(local_t, stagger, 0.80 + stagger));

        // Curve slightly perpendicular to the chord so crossing cards weave gracefully
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let curve_sign = if card_index.is_multiple_of(2) { 1.0 } else { -1.0 };
        let curve_mag = arch(t) * 34.0 * curve_sign;
        let nx = -dy / len;
        let ny = dx / len;

        CardTransform {
            x: lerp(x0, x1, t) + nx * curve_mag,
            y: lerp(y0, y1, t) + ny * curve_mag,
            rotation_deg: lerp(r0, r1, t) + arch(t) * 18.0 * curve_sign,
            scale: 1.0 + arch(t) * 0.07,
            opacity: 1.0,
            face_up: false,
        }
    }

    fn sample_row_shuffle(
        row: usize,
        from_col: usize,
        to_col: usize,
        local_t: f32,
    ) -> CardTransform {
        let (x0, y0) = Self::row_pose(row, from_col);
        let (x1, y1) = Self::row_pose(row, to_col);

        let stagger = (from_col % 4) as f32 * 0.04;
        let t = ease_in_out_cubic(segment(local_t, stagger, 0.82 + stagger));

        let dir_sign = if to_col >= from_col { -1.0 } else { 1.0 };
        let hop = if from_col == to_col {
            0.0
        } else {
            arch(t) * 28.0 * dir_sign
        };
        let tilt = if from_col == to_col {
            0.0
        } else {
            arch(t) * 12.0 * -dir_sign
        };

        CardTransform {
            x: lerp(x0, x1, t),
            y: lerp(y0, y1, t) + hop,
            rotation_deg: tilt,
            scale: 1.0 + if from_col == to_col { 0.0 } else { arch(t) * 0.05 },
            opacity: 1.0,
            face_up: false,
        }
    }
}

impl CardAnimation for GrandShuffleAnimation {
    fn id(&self) -> &'static str {
        "grand-shuffle"
    }

    fn name(&self) -> &'static str {
        "Grand Shuffle"
    }

    fn description(&self) -> &'static str {
        "Spiral into a ring, far-away swaps, dual ribbon rows, in-row shuffles, and a casino cut & riffle."
    }

    fn duration_secs(&self) -> f32 {
        T_TOTAL
    }

    fn card_count(&self) -> usize {
        CARD_COUNT
    }

    fn sound_cues(&self) -> &'static [(f32, SoundCue)] {
        GRAND_SOUND_CUES
    }

    fn sample(&self, card_index: usize, elapsed_secs: f32) -> CardTransform {
        let elapsed = elapsed_secs.clamp(0.0, T_TOTAL);
        let (stack_x, stack_y) = Self::stack_pose(card_index);

        if elapsed <= 0.0 || elapsed >= T_TOTAL {
            return CardTransform {
                x: stack_x,
                y: stack_y,
                ..CardTransform::default()
            };
        }

        // Act 1: Deal one card at a time from the top of the deck, spiraling out into the ring
        if elapsed < T_SPIRAL_END {
            // Highest card_index is visually on top of the stack, so it leaves first.
            let deal_order = CARD_COUNT - 1 - card_index;
            let launch_step = 0.055;
            let flight_duration = 0.34;
            let start = deal_order as f32 * launch_step;
            let end = (start + flight_duration).min(T_SPIRAL_END);

            if elapsed <= start {
                return CardTransform {
                    x: stack_x,
                    y: stack_y,
                    ..CardTransform::default()
                };
            }

            let t = ease_out_cubic(segment(elapsed, start, end));
            let target_angle = -PI + (card_index as f32 / CARD_COUNT as f32) * TAU;
            let spiral_angle = target_angle - (1.0 - t) * PI * 0.85;
            let rx = RING_RX * t;
            let ry = RING_RY * t;

            let x = lerp(stack_x, rx * spiral_angle.cos(), t);
            let y = lerp(stack_y, ry * spiral_angle.sin(), t) - arch(t) * 14.0;
            let target_rot = target_angle.to_degrees() + 90.0;
            let rot = lerp(0.0, target_rot, t);

            return CardTransform {
                x,
                y,
                rotation_deg: rot,
                scale: 1.0 + arch(t) * 0.06,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Act 2a: First far-away ring swap wave
        if elapsed < T_RING_SWAP1_END {
            let local_t = segment(elapsed, T_SPIRAL_END, T_RING_SWAP1_END);
            return Self::sample_ring_swap(card_index, self.ring_slot_1[card_index], card_index, local_t);
        }

        // Act 2b: Second far-away ring swap wave
        if elapsed < T_RING_SWAP2_END {
            let local_t = segment(elapsed, T_RING_SWAP1_END, T_RING_SWAP2_END);
            return Self::sample_ring_swap(
                self.ring_slot_1[card_index],
                self.ring_slot_2[card_index],
                card_index,
                local_t,
            );
        }

        // Act 3: Split the ring into two ribbons forming two rows
        if elapsed < T_ROWS_SPLIT_END {
            let (rx0, ry0, r0) = Self::ring_pose(self.ring_slot_2[card_index]);
            let (row, col) = self.row_assign[card_index];
            let (tx, ty) = Self::row_pose(row, col);

            let stagger = (col as f32 / HALF_COUNT as f32) * 0.28;
            let t = ease_in_out_cubic(segment(
                elapsed,
                T_RING_SWAP2_END + stagger,
                T_ROWS_SPLIT_END - 0.05,
            ));

            return CardTransform {
                x: lerp(rx0, tx, t),
                y: lerp(ry0, ty, t) - arch(t) * 14.0,
                rotation_deg: lerp(r0, 0.0, t),
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Act 4a: First random in-row shuffle wave
        if elapsed < T_ROW_SHUFFLE1_END {
            let (row, col0) = self.row_assign[card_index];
            let col1 = self.row_col_1[card_index];
            let local_t = segment(elapsed, T_ROWS_SPLIT_END, T_ROW_SHUFFLE1_END);
            return Self::sample_row_shuffle(row, col0, col1, local_t);
        }

        // Act 4b: Second random in-row shuffle wave
        if elapsed < T_ROW_SHUFFLE2_END {
            let (row, _) = self.row_assign[card_index];
            let col1 = self.row_col_1[card_index];
            let col2 = self.row_col_2[card_index];
            let local_t = segment(elapsed, T_ROW_SHUFFLE1_END, T_ROW_SHUFFLE2_END);
            return Self::sample_row_shuffle(row, col1, col2, local_t);
        }

        // Act 5a: Gather both rows into one tight center stack
        if elapsed < T_GATHER_END {
            let (row, _) = self.row_assign[card_index];
            let col2 = self.row_col_2[card_index];
            let (rx, ry) = Self::row_pose(row, col2);

            let stagger = (col2 as f32 / HALF_COUNT as f32) * 0.18;
            let t = ease_in_out_cubic(segment(
                elapsed,
                T_ROW_SHUFFLE2_END + stagger,
                T_GATHER_END,
            ));
            let sweep_rot = if row == 0 { -10.0 } else { 10.0 };

            return CardTransform {
                x: lerp(rx, stack_x, t),
                y: lerp(ry, stack_y, t) - arch(t) * 16.0,
                rotation_deg: arch(t) * sweep_rot,
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Act 5b..5d: Cut somewhere in half & casino riffle-bridge flip into final stack
        let is_right = card_index >= self.cut_index;
        let side = if is_right { 1.0_f32 } else { -1.0_f32 };
        let half_len = if is_right {
            CARD_COUNT - self.cut_index
        } else {
            self.cut_index
        };
        let order_in_half = if is_right {
            card_index - self.cut_index
        } else {
            card_index
        };
        let half_frac = order_in_half as f32 / (half_len.max(1) as f32);

        let split_x = side * 82.0 + (order_in_half as f32) * 0.2 * side;
        let split_y = -(order_in_half as f32) * 0.65;
        let split_rot = side * 8.5;

        let interleave_x = side * 14.0 + stack_x * 0.5;
        let interleave_y = -(order_in_half as f32 * 2.0 + if is_right { 1.0 } else { 0.0 }) * 0.42
            + (CARD_COUNT as f32 * 0.21);
        let interleave_rot = side * 3.0;

        // Cut split
        if elapsed < T_CUT_END {
            let t = ease_in_out_cubic(segment(elapsed, T_GATHER_END, T_CUT_END));
            return CardTransform {
                x: lerp(stack_x, split_x, t),
                y: lerp(stack_y, split_y, t) - arch(t) * 8.0,
                rotation_deg: lerp(0.0, split_rot, t),
                scale: 1.0,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Riffle interleave + bridge flip
        if elapsed < T_RIFFLE_END {
            let local_start = T_CUT_END + half_frac * 0.36 + if is_right { 0.025 } else { 0.0 };
            let local_end = (local_start + 0.34).min(T_RIFFLE_END);
            let t = ease_out_cubic(segment(elapsed, local_start, local_end));
            let bridge_lift = arch(t) * (28.0 + half_frac * 10.0);
            let flip_kick = arch(t) * (-side * 14.0);

            return CardTransform {
                x: lerp(split_x, interleave_x, t),
                y: lerp(split_y, interleave_y, t) - bridge_lift,
                rotation_deg: lerp(split_rot, interleave_rot, t) + flip_kick,
                scale: 1.0 + arch(t) * 0.06,
                opacity: 1.0,
                face_up: false,
            };
        }

        // Final square into tight stack
        let t = ease_in_out_cubic(segment(elapsed, T_RIFFLE_END, T_TOTAL));
        CardTransform {
            x: lerp(interleave_x, stack_x, t),
            y: lerp(interleave_y, stack_y, t) - arch(t) * 6.0,
            rotation_deg: lerp(interleave_rot, 0.0, t),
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
    fn grand_shuffle_starts_and_ends_squared() {
        let anim = GrandShuffleAnimation::new();
        for idx in 0..anim.card_count() {
            let start = anim.sample(idx, 0.0);
            let end = anim.sample(idx, anim.duration_secs());
            assert_eq!(start, end);
            assert_eq!(start.rotation_deg, 0.0);
        }
    }

    #[test]
    fn ring_swaps_are_far_away_bijections() {
        let mut rng = Rng::new(42);
        let map = far_ring_swap_map(CARD_COUNT, &mut rng);
        assert_eq!(map.len(), CARD_COUNT);

        let mut seen = [false; CARD_COUNT];
        for (i, &target) in map.iter().enumerate() {
            assert!(!seen[target], "duplicate target slot {target}");
            seen[target] = true;
            assert!(
                circular_dist(i, target, CARD_COUNT) >= 7,
                "expected far-away swap for {i} -> {target}"
            );
        }
    }

    #[test]
    fn grand_shuffle_forms_two_distinct_rows_and_cuts_near_half() {
        let anim = GrandShuffleAnimation::new();
        assert!((10..=14).contains(&anim.cut_index));

        // At end of Act 3, half the cards are in top row (~-74) and half in bottom row (~+74)
        let mut top_count = 0;
        let mut bot_count = 0;
        for idx in 0..anim.card_count() {
            let tr = anim.sample(idx, T_ROWS_SPLIT_END - 0.001);
            if tr.y < -50.0 {
                top_count += 1;
            } else if tr.y > 50.0 {
                bot_count += 1;
            }
        }
        assert_eq!(top_count, HALF_COUNT);
        assert_eq!(bot_count, HALF_COUNT);
    }
}
