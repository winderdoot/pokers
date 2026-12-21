//! Single declarative sound configuration table for the poker app.
//!
//! To change which sound(s) play for any game action or phase, edit `cue_config()` below.
//! Every referenced file is decoded and sliced **once at app launch** into an in-memory
//! `SoundBank`, so gameplay playback performs zero file I/O or decoding.

/// Logical sound event triggered by poker gameplay, animations, or UI interactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundCue {
    // Shuffling (synced between Active Table and Animation Viewer)
    ShuffleSweep,
    ShuffleSlide,
    ShuffleRiffle,

    // Dealing & card handling
    CardDeal,
    CardPickup,
    CardFlip,
    CardFold,

    // Betting actions
    ActionCheck,
    ActionCall,
    ActionRaise,
    ActionAllIn,

    // Showdown / reveal phase
    ShowdownPresent,
    ShowdownRevealLow,
    ShowdownRevealHigh,

    // UI interactions
    UiButtonClick,

    // Winnings / payout phase
    WinnerSpotlight,
    PotAwardLaunch,
    PotAwardLand,
}

impl SoundCue {
    /// Every cue variant, used once at app launch to pre-load and pre-slice the `SoundBank`.
    pub const ALL: &'static [Self] = &[
        Self::ShuffleSweep,
        Self::ShuffleSlide,
        Self::ShuffleRiffle,
        Self::CardDeal,
        Self::CardPickup,
        Self::CardFlip,
        Self::CardFold,
        Self::ActionCheck,
        Self::ActionCall,
        Self::ActionRaise,
        Self::ActionAllIn,
        Self::ShowdownPresent,
        Self::ShowdownRevealLow,
        Self::ShowdownRevealHigh,
        Self::UiButtonClick,
        Self::WinnerSpotlight,
        Self::PotAwardLaunch,
        Self::PotAwardLand,
    ];

    /// Maps a showdown `RarityTier` (`0..=5`) to a subtle vs. dramatic reveal cue.
    pub const fn showdown_reveal_for_rarity(rarity_tier: i32) -> Self {
        if rarity_tier >= 3 {
            Self::ShowdownRevealHigh
        } else {
            Self::ShowdownRevealLow
        }
    }
}

/// Specifies either a whole audio file or a non-destructive `[start_ms..end_ms]` slice
/// extracted once at startup with click-free fade-in/fade-out envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipSpec {
    /// Relative path inside `crates/poker-app/assets/`.
    pub path: &'static str,
    /// Optional start timestamp in milliseconds (`None` = start of file).
    pub start_ms: Option<u32>,
    /// Optional end timestamp in milliseconds (`None` = end of file).
    pub end_ms: Option<u32>,
    /// Short fade-in at clip start to avoid clicks.
    pub fade_in_ms: u32,
    /// Short fade-out at clip end to avoid clicks.
    pub fade_out_ms: u32,
    /// Trim leading near-silence before the transient attack once at startup.
    pub trim_silence: bool,
}

impl ClipSpec {
    /// Use an entire audio file as-is (with leading-silence trim and snappy 1 ms attack).
    pub const fn file(path: &'static str) -> Self {
        Self {
            path,
            start_ms: None,
            end_ms: None,
            fade_in_ms: 1,
            fade_out_ms: 8,
            trim_silence: true,
        }
    }

    /// Extract `[start_ms..end_ms]` from a multi-sound file once at app launch.
    pub const fn slice(path: &'static str, start_ms: u32, end_ms: u32) -> Self {
        Self {
            path,
            start_ms: Some(start_ms),
            end_ms: Some(end_ms),
            fade_in_ms: 6,
            fade_out_ms: 35,
            trim_silence: true,
        }
    }

    pub const fn with_fades(mut self, fade_in_ms: u32, fade_out_ms: u32) -> Self {
        self.fade_in_ms = fade_in_ms;
        self.fade_out_ms = fade_out_ms;
        self
    }
}

/// Controls how consecutive plays of the same cue blend together in the mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    /// Layer multiple voices freely (soft-limited on the master mix bus).
    /// `min_gap_ms` suppresses accidental duplicate triggers within that window.
    Overlap { min_gap_ms: u32 },
    /// Smoothly fade out any active voice of the same cue over `fade_ms`
    /// while the new voice begins. Ideal for chimes, jazz chords, and shuffles.
    Crossfade { fade_ms: u32 },
}

/// Per-cue playback configuration.
#[derive(Debug, Clone, Copy)]
pub struct CueConfig {
    /// Pool of variants picked randomly (never repeating the same variant back-to-back).
    pub variants: &'static [ClipSpec],
    /// Base loudness multiplier (`0.0..=1.5`).
    pub gain: f32,
    /// Random playback-rate jitter (e.g. `0.04` = ±4% speed/pitch variation).
    pub pitch_jitter: f32,
    /// Random loudness jitter (e.g. `0.08` = ±8% volume variation).
    pub gain_jitter: f32,
    /// Blending policy when triggered repeatedly in succession.
    pub blend: BlendMode,
}

const CARD_SLIDES: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-2.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-3.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-4.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-5.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-6.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-7.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-slide-8.ogg"),
];

const CARD_PLACES: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/card-place-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-place-2.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-place-3.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-place-4.ogg"),
];

const CARD_SHOVES: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/card-shove-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-shove-2.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-shove-3.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-shove-4.ogg"),
];

#[allow(dead_code)]
const CARD_FANS: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/card-fan-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/card-fan-2.ogg"),
];

const CHIP_LAYS: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/chip-lay-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chip-lay-2.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chip-lay-3.ogg"),
];

const CHIP_HANDLES: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/chips-handle-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-handle-2.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-handle-3.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-handle-4.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-handle-5.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-handle-6.ogg"),
];

const CHIP_COLLIDES: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/chips-collide-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-collide-2.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-collide-3.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-collide-4.ogg"),
];

const CHIP_STACKS: &[ClipSpec] = &[
    ClipSpec::file("kenney_casino-audio/Audio/chips-stack-1.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-stack-2.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-stack-3.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-stack-4.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-stack-5.ogg"),
    ClipSpec::file("kenney_casino-audio/Audio/chips-stack-6.ogg"),
];

const KNOCK_PATH: &str = "knocks/679772__ominouswhoosh__knocking-on-wood.wav";
const JAZZ_PATH: &str = "jazz/770969__nicpressley__jazz-chords-gm-approximately.wav";
const SHOWDOWN_GUITAR_PATH: &str = "jazz/865597__malusmonsta__jazzy_guitar_dm_85bpm.wav";
const CLICKS_PATH: &str = "clicks/538236__designdean__minimal-ui-pack-pops-clicks-ticks.wav";
const RIFFLE_PATH: &str = "cards/678815__atahankahraman__cards.wav";

/// First 3 repetitions of the 4.5 s jazzy Dm guitar phrase (6.0 s loop period: 0s, 6s, 12s).
const SHOWDOWN_GUITAR: &[ClipSpec] = &[
    ClipSpec::slice(SHOWDOWN_GUITAR_PATH, 0, 4550).with_fades(6, 260),
    ClipSpec::slice(SHOWDOWN_GUITAR_PATH, 5990, 10550).with_fades(6, 260),
    ClipSpec::slice(SHOWDOWN_GUITAR_PATH, 11990, 16550).with_fades(6, 260),
];

/// ~560 ms riffle bursts sliced once at launch to match the riffle interleave phases.
const RIFFLE_BURSTS: &[ClipSpec] = &[
    ClipSpec::slice(RIFFLE_PATH, 0, 560).with_fades(8, 65),
    ClipSpec::slice(RIFFLE_PATH, 1200, 1760).with_fades(8, 65),
    ClipSpec::slice(RIFFLE_PATH, 1700, 2260).with_fades(8, 65),
    ClipSpec::slice(RIFFLE_PATH, 2480, 3040).with_fades(8, 65),
];

/// 3rd, 4th, and 5th click attacks trimmed tightly to their exact transient snaps (0.63+ peak).
const UI_CLICKS: &[ClipSpec] = &[
    ClipSpec::slice(CLICKS_PATH, 3658, 3880).with_fades(1, 20),
    ClipSpec::slice(CLICKS_PATH, 5288, 5520).with_fades(1, 20),
    ClipSpec::slice(CLICKS_PATH, 6908, 7140).with_fades(1, 20),
];

const CHIME_REVEAL_LOW: &[ClipSpec] = &[
    ClipSpec::file("chimes/660863__drooler__chime-improper.flac").with_fades(4, 80),
];

const CHIME_REVEAL_HIGH: &[ClipSpec] = &[
    ClipSpec::slice("chimes/398496__anthousai__wind-chimes-single-04.wav", 0, 2400)
        .with_fades(6, 220),
    ClipSpec::slice("chimes/753819__harrisonlace__pleasant_ui_trill.wav", 0, 2200)
        .with_fades(6, 200),
];

/// Double-knock slices from `knocking-on-wood.wav` (3 natural poker-table check taps).
const WOOD_KNOCKS: &[ClipSpec] = &[
    ClipSpec::slice(KNOCK_PATH, 3150, 3560).with_fades(4, 30),
    ClipSpec::slice(KNOCK_PATH, 4690, 5080).with_fades(4, 30),
    ClipSpec::slice(KNOCK_PATH, 6170, 6560).with_fades(4, 30),
];

/// Full-sustain jazz chord stingers (~3.8–4.15 s) sliced right up to the next chord once at launch.
const JAZZ_CHORDS: &[ClipSpec] = &[
    ClipSpec::slice(JAZZ_PATH, 4840, 8680).with_fades(8, 350),
    ClipSpec::slice(JAZZ_PATH, 8700, 12780).with_fades(8, 350),
    ClipSpec::slice(JAZZ_PATH, 41120, 45280).with_fades(8, 350),
    ClipSpec::slice(JAZZ_PATH, 45320, 49340).with_fades(8, 350),
    ClipSpec::slice(JAZZ_PATH, 49380, 53340).with_fades(8, 350),
    ClipSpec::slice(JAZZ_PATH, 53380, 57460).with_fades(8, 350),
];

/// Central mapping from every `SoundCue` to its audio variants, mix gain, jitter, and blending.
pub const fn cue_config(cue: SoundCue) -> CueConfig {
    match cue {
        // --- Shuffling (CasinoWash, GrandShuffle, Riffle) ---
        SoundCue::ShuffleSweep => CueConfig {
            variants: CARD_SHOVES,
            gain: 0.62,
            pitch_jitter: 0.05,
            gain_jitter: 0.08,
            blend: BlendMode::Overlap { min_gap_ms: 25 },
        },
        SoundCue::ShuffleSlide => CueConfig {
            variants: CARD_SLIDES,
            gain: 0.58,
            pitch_jitter: 0.06,
            gain_jitter: 0.08,
            blend: BlendMode::Overlap { min_gap_ms: 0 },
        },
        SoundCue::ShuffleRiffle => CueConfig {
            variants: RIFFLE_BURSTS,
            gain: 0.80,
            pitch_jitter: 0.03,
            gain_jitter: 0.05,
            blend: BlendMode::Overlap { min_gap_ms: 80 },
        },

        // --- Dealing & Card Handling ---
        SoundCue::CardDeal => CueConfig {
            variants: CARD_SLIDES,
            gain: 0.68,
            pitch_jitter: 0.05,
            gain_jitter: 0.08,
            blend: BlendMode::Overlap { min_gap_ms: 35 },
        },
        SoundCue::CardPickup => CueConfig {
            variants: CARD_SHOVES,
            gain: 0.62,
            pitch_jitter: 0.04,
            gain_jitter: 0.06,
            blend: BlendMode::Crossfade { fade_ms: 30 },
        },
        SoundCue::CardFlip => CueConfig {
            variants: CARD_PLACES,
            gain: 0.78,
            pitch_jitter: 0.05,
            gain_jitter: 0.07,
            blend: BlendMode::Overlap { min_gap_ms: 25 },
        },
        SoundCue::CardFold => CueConfig {
            variants: CARD_SHOVES,
            gain: 0.72,
            pitch_jitter: 0.04,
            gain_jitter: 0.07,
            blend: BlendMode::Overlap { min_gap_ms: 30 },
        },

        // --- Betting Actions ---
        SoundCue::ActionCheck => CueConfig {
            variants: WOOD_KNOCKS,
            gain: 0.78,
            pitch_jitter: 0.04,
            gain_jitter: 0.08,
            blend: BlendMode::Overlap { min_gap_ms: 40 },
        },
        SoundCue::ActionCall => CueConfig {
            variants: CHIP_LAYS,
            gain: 0.78,
            pitch_jitter: 0.05,
            gain_jitter: 0.07,
            blend: BlendMode::Overlap { min_gap_ms: 30 },
        },
        SoundCue::ActionRaise => CueConfig {
            variants: CHIP_HANDLES,
            gain: 0.85,
            pitch_jitter: 0.05,
            gain_jitter: 0.07,
            blend: BlendMode::Overlap { min_gap_ms: 30 },
        },
        SoundCue::ActionAllIn => CueConfig {
            variants: CHIP_COLLIDES,
            gain: 0.95,
            pitch_jitter: 0.04,
            gain_jitter: 0.05,
            blend: BlendMode::Overlap { min_gap_ms: 35 },
        },

        // --- Showdown / Reveal Phase ---
        SoundCue::ShowdownPresent => CueConfig {
            variants: SHOWDOWN_GUITAR,
            gain: 0.72,
            pitch_jitter: 0.0,
            gain_jitter: 0.0,
            blend: BlendMode::Crossfade { fade_ms: 80 },
        },
        SoundCue::ShowdownRevealLow => CueConfig {
            variants: CHIME_REVEAL_LOW,
            gain: 0.55,
            pitch_jitter: 0.0,
            gain_jitter: 0.0,
            blend: BlendMode::Crossfade { fade_ms: 60 },
        },
        SoundCue::ShowdownRevealHigh => CueConfig {
            variants: CHIME_REVEAL_HIGH,
            gain: 0.62,
            pitch_jitter: 0.0,
            gain_jitter: 0.0,
            blend: BlendMode::Crossfade { fade_ms: 70 },
        },

        // --- UI Interactions ---
        SoundCue::UiButtonClick => CueConfig {
            variants: UI_CLICKS,
            gain: 0.65,
            pitch_jitter: 0.03,
            gain_jitter: 0.06,
            blend: BlendMode::Overlap { min_gap_ms: 20 },
        },

        // --- Winnings / Payout Phase ---
        SoundCue::WinnerSpotlight => CueConfig {
            variants: JAZZ_CHORDS,
            gain: 0.68,
            pitch_jitter: 0.0,
            gain_jitter: 0.0,
            blend: BlendMode::Crossfade { fade_ms: 80 },
        },
        SoundCue::PotAwardLaunch => CueConfig {
            variants: CHIP_COLLIDES,
            gain: 0.78,
            pitch_jitter: 0.05,
            gain_jitter: 0.07,
            blend: BlendMode::Overlap { min_gap_ms: 40 },
        },
        SoundCue::PotAwardLand => CueConfig {
            variants: CHIP_STACKS,
            gain: 0.82,
            pitch_jitter: 0.05,
            gain_jitter: 0.07,
            blend: BlendMode::Overlap { min_gap_ms: 40 },
        },
    }
}
