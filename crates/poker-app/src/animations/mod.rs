pub mod casino_wash;
pub mod grand_shuffle;
pub mod quick_cut;
pub mod riffle_shuffle;
pub mod timeline;

use crate::AnimatedCardData;
use crate::audio::SoundCue;
use crate::models::card::{RANKS, suit_symbol};
use slint::SharedString;

/// Per-card spatial and visual transform sampled at a point in time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardTransform {
    pub x: f32,
    pub y: f32,
    pub rotation_deg: f32,
    pub scale: f32,
    pub opacity: f32,
    pub face_up: bool,
}

impl Default for CardTransform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            rotation_deg: 0.0,
            scale: 1.0,
            opacity: 1.0,
            face_up: false,
        }
    }
}

/// Reusable, deterministic card animation contract.
///
/// Implement this trait in a submodule of `animations/` to add new deck or card
/// choreographies that can be previewed in the Animation Viewer and reused on
/// the Active Table later.
pub trait CardAnimation {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn duration_secs(&self) -> f32;
    fn card_count(&self) -> usize;
    fn sample(&self, card_index: usize, elapsed_secs: f32) -> CardTransform;

    /// Timed sound cues `(elapsed_secs, SoundCue)` synced to this animation's trajectories.
    /// Consumed identically by both the Animation Viewer and Active Table.
    fn sound_cues(&self) -> &'static [(f32, SoundCue)] {
        &[]
    }
}

/// Returns the catalog of prepared animations available to both the Animation Viewer
/// and the Active Table's shuffle options.
pub fn catalog() -> Vec<Box<dyn CardAnimation>> {
    vec![
        Box::new(riffle_shuffle::RiffleShuffleAnimation::new()),
        Box::new(quick_cut::QuickCutAnimation::new()),
        Box::new(casino_wash::CasinoWashAnimation::new()),
        Box::new(grand_shuffle::GrandShuffleAnimation::new()),
    ]
}

/// Samples all cards of an animation at `elapsed_secs` into Slint `AnimatedCardData`.
pub fn sample_frame(animation: &dyn CardAnimation, elapsed_secs: f32) -> Vec<AnimatedCardData> {
    let count = animation.card_count();
    let mut out = Vec::with_capacity(count);
    for idx in 0..count {
        let suit_index = (idx / 13) as i32 % 4;
        let rank = RANKS[idx % RANKS.len()];
        let tr = animation.sample(idx, elapsed_secs);
        out.push(AnimatedCardData {
            rank: SharedString::from(rank),
            suit: SharedString::from(suit_symbol(suit_index)),
            suit_index,
            face_up: tr.face_up,
            x_px: tr.x,
            y_px: tr.y,
            rotation_deg: tr.rotation_deg,
            scale: tr.scale,
            opacity: tr.opacity,
        });
    }
    out
}

/// Shared easing & timeline helpers for building modular card animations.
pub mod easing {
    pub fn clamp01(t: f32) -> f32 {
        t.clamp(0.0, 1.0)
    }

    pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
        a + (b - a) * t
    }

    pub fn ease_in_out_cubic(t: f32) -> f32 {
        let t = clamp01(t);
        if t < 0.5 {
            4.0 * t * t * t
        } else {
            1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
        }
    }

    pub fn ease_out_cubic(t: f32) -> f32 {
        let t = clamp01(t);
        1.0 - (1.0 - t).powi(3)
    }

    /// Maps `elapsed` into `[0.0, 1.0]` over the window `[start, end]`.
    pub fn segment(elapsed: f32, start: f32, end: f32) -> f32 {
        if end <= start {
            return if elapsed >= end { 1.0 } else { 0.0 };
        }
        clamp01((elapsed - start) / (end - start))
    }

    /// Smooth arch peaking at `1.0` at `t = 0.5` and returning to `0.0` at `0.0` and `1.0`.
    pub fn arch(t: f32) -> f32 {
        let t = clamp01(t);
        (t * std::f32::consts::PI).sin()
    }

    /// Ease-out with a subtle overshoot pop (great for card reveals and winner badges).
    pub fn ease_out_back(t: f32) -> f32 {
        let t = clamp01(t);
        let c1 = 1.70158;
        let c3 = c1 + 1.0;
        1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
    }

    /// Smooth `0.0..=1.0` sine pulse for glowing highlights and prompts.
    pub fn pulse(t: f32, cycles: f32) -> f32 {
        0.5 - 0.5 * (clamp01(t) * cycles * 2.0 * std::f32::consts::PI).cos()
    }
}
