use std::time::Duration;

use poker_bots::EnvKeyConfig;
use rand::Rng;

/// Controls how showdown and pot distribution steps advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PayoutPacing {
    /// Prompts once before reveals and once before pots, playing each stage at 2.5s.
    AutoSlow,
    #[default]
    /// Pauses and prompts for a click before every reveal, spotlight, and pot.
    StepByStep,
}

impl PayoutPacing {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::AutoSlow => 0,
            Self::StepByStep => 1,
        }
    }

    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::StepByStep,
            _ => Self::AutoSlow,
        }
    }
}

/// Controls the deck shuffle animation played at the start of each hand.
/// Synced directly with the `CardAnimation` catalog in the Animation Viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShuffleStyle {
    /// Two-pass casino riffle shuffle (`RiffleShuffleAnimation`).
    #[default]
    Riffle,
    /// Crisp casino table cut (`QuickCutAnimation`).
    QuickCut,
    /// Classic poker-room felt wash scramble (`CasinoWashAnimation`).
    CasinoWash,
    /// Multi-act Grand Shuffle (`GrandShuffleAnimation`).
    Grand,
    /// Skip the shuffle animation and deal immediately.
    Off,
}

impl ShuffleStyle {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::Riffle => 0,
            Self::QuickCut => 1,
            Self::CasinoWash => 2,
            Self::Grand => 3,
            Self::Off => 4,
        }
    }

    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::QuickCut,
            2 => Self::CasinoWash,
            3 => Self::Grand,
            4 => Self::Off,
            _ => Self::Riffle,
        }
    }
}

/// Randomized thinking delay range (in milliseconds) for bots in the desktop UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotThinkDelay {
    pub min_ms: u64,
    pub max_ms: u64,
}

impl BotThinkDelay {
    /// Default UI thinking window: 650 ms – 2000 ms (never exceeds 2 seconds).
    pub const DEFAULT: Self = Self::new(650, 2_000);

    pub const fn new(min_ms: u64, max_ms: u64) -> Self {
        if min_ms <= max_ms {
            Self { min_ms, max_ms }
        } else {
            Self {
                min_ms: max_ms,
                max_ms: min_ms,
            }
        }
    }

    /// Samples a random delay within `[min_ms, max_ms]` using `rng`.
    pub fn sample_duration<R: Rng + ?Sized>(&self, rng: &mut R) -> Duration {
        let ms = if self.min_ms >= self.max_ms {
            self.min_ms
        } else {
            rng.random_range(self.min_ms..=self.max_ms)
        };
        Duration::from_millis(ms)
    }
}

impl Default for BotThinkDelay {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Master sound effects volume percentage (`0..=100`, where `0` is muted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundVolume(u8);

impl SoundVolume {
    pub const DEFAULT: Self = Self(75);

    pub fn from_i32(value: i32) -> Self {
        Self(value.clamp(0, 100) as u8)
    }

    pub fn as_i32(self) -> i32 {
        i32::from(self.0)
    }

    pub fn volume(self) -> f32 {
        f32::from(self.0) / 100.0
    }

    pub fn is_muted(self) -> bool {
        self.0 == 0
    }
}

impl Default for SoundVolume {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Proportional global UI scale percentage (`80..=130`, step `5`, default `100`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiScale(u16);

impl UiScale {
    pub const MIN_PERCENT: i32 = 80;
    pub const MAX_PERCENT: i32 = 130;
    pub const DEFAULT: Self = Self(100);

    pub fn from_i32(value: i32) -> Self {
        let clamped = value.clamp(Self::MIN_PERCENT, Self::MAX_PERCENT);
        // Snap to 5% increments to keep crisp, balanced steps.
        let snapped = ((clamped + 2) / 5) * 5;
        Self(snapped.clamp(Self::MIN_PERCENT, Self::MAX_PERCENT) as u16)
    }

    pub fn as_i32(self) -> i32 {
        i32::from(self.0)
    }

    pub fn factor(self) -> f32 {
        f32::from(self.0) / 100.0
    }
}

impl Default for UiScale {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Shared user preferences editable from both the Launcher and Active Table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameOptions {
    pub payout_pacing: PayoutPacing,
    pub shuffle_style: ShuffleStyle,
    pub sound_volume: SoundVolume,
    pub ui_scale: UiScale,
    pub bot_think_delay: BotThinkDelay,
    pub show_llm_thoughts: bool,
    pub env_config: EnvKeyConfig,
}

impl Default for GameOptions {
    fn default() -> Self {
        Self {
            payout_pacing: PayoutPacing::default(),
            shuffle_style: ShuffleStyle::default(),
            sound_volume: SoundVolume::default(),
            ui_scale: UiScale::default(),
            bot_think_delay: BotThinkDelay::default(),
            show_llm_thoughts: true,
            env_config: EnvKeyConfig::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;

    #[test]
    fn options_round_trip_with_slint_ints() {
        assert_eq!(PayoutPacing::from_i32(PayoutPacing::AutoSlow.as_i32()), PayoutPacing::AutoSlow);
        assert_eq!(PayoutPacing::from_i32(PayoutPacing::StepByStep.as_i32()), PayoutPacing::StepByStep);
        assert_eq!(PayoutPacing::from_i32(99), PayoutPacing::AutoSlow);

        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::Riffle.as_i32()), ShuffleStyle::Riffle);
        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::QuickCut.as_i32()), ShuffleStyle::QuickCut);
        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::CasinoWash.as_i32()), ShuffleStyle::CasinoWash);
        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::Grand.as_i32()), ShuffleStyle::Grand);
        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::Off.as_i32()), ShuffleStyle::Off);
        assert_eq!(ShuffleStyle::from_i32(42), ShuffleStyle::Riffle);

        assert_eq!(SoundVolume::from_i32(-10).as_i32(), 0);
        assert!(SoundVolume::from_i32(0).is_muted());
        assert_eq!(SoundVolume::from_i32(75).as_i32(), 75);
        assert!(!SoundVolume::from_i32(75).is_muted());
        assert_eq!(SoundVolume::from_i32(150).as_i32(), 100);

        assert_eq!(UiScale::from_i32(40).as_i32(), 80);
        assert_eq!(UiScale::from_i32(100).as_i32(), 100);
        assert!((UiScale::from_i32(115).factor() - 1.15).abs() < 1e-6);
        assert_eq!(UiScale::from_i32(200).as_i32(), 130);
    }

    #[test]
    fn bot_think_delay_samples_within_bounds_and_normalizes_inverted_ranges() {
        let mut rng = StdRng::seed_from_u64(42);
        let default_delay = BotThinkDelay::default();
        let mut seen_distinct = false;
        let first = default_delay.sample_duration(&mut rng);
        for _ in 0..50 {
            let d = default_delay.sample_duration(&mut rng);
            assert!(d >= Duration::from_millis(default_delay.min_ms));
            assert!(d <= Duration::from_millis(default_delay.max_ms));
            if d != first {
                seen_distinct = true;
            }
        }
        assert!(seen_distinct, "bot delay should vary randomly across turns");

        let fixed = BotThinkDelay::new(500, 500);
        assert_eq!(fixed.sample_duration(&mut rng), Duration::from_millis(500));

        let inverted = BotThinkDelay::new(1_500, 800);
        assert_eq!(inverted.min_ms, 800);
        assert_eq!(inverted.max_ms, 1_500);
    }
}
