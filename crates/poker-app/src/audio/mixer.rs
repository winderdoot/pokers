//! Pure-Rust polyphonic stereo mixer with crossfading, pitch interpolation, and soft limiting.

use std::sync::Arc;

use crate::audio::config::{BlendMode, SoundCue};
use crate::audio::decode::OUTPUT_CHANNELS;

const MAX_ACTIVE_VOICES: usize = 32;

/// Command sent from the UI thread to the `tinyaudio` audio callback thread.
pub enum MixerCommand {
    Play {
        cue: SoundCue,
        samples: Arc<Vec<f32>>,
        gain: f32,
        playback_rate: f32,
        blend: BlendMode,
    },
    SetVolume(f32),
    SetMuted(bool),
}

struct ActiveVoice {
    cue: SoundCue,
    samples: Arc<Vec<f32>>,
    /// Fractional frame index into `samples` (each frame is 2 `f32` values: L, R).
    pos_frames: f64,
    playback_rate: f64,
    gain: f32,
    /// Optional smooth fade-out when superseded by `BlendMode::Crossfade`.
    fade_out_remaining: Option<u32>,
    fade_out_total: u32,
    /// Short ramp-in when replacing a crossfaded voice.
    fade_in_elapsed: u32,
    fade_in_total: u32,
    /// Age in output frames since this voice started (used for `min_gap_ms` debounce).
    age_frames: u64,
}

impl ActiveVoice {
    fn frame_count(&self) -> usize {
        self.samples.len() / OUTPUT_CHANNELS
    }

    fn is_finished(&self) -> bool {
        if let Some(rem) = self.fade_out_remaining
            && rem == 0
        {
            return true;
        }
        (self.pos_frames as usize) >= self.frame_count()
    }
}

/// Real-time mixer state driven by the `cpal` audio callback (and directly unit-testable).
pub struct MixerState {
    sample_rate: u32,
    voices: Vec<ActiveVoice>,
    master_volume: f32,
    muted: bool,
}

impl MixerState {
    pub fn new(sample_rate: u32, master_volume: f32, muted: bool) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000),
            voices: Vec::with_capacity(MAX_ACTIVE_VOICES),
            master_volume: master_volume.clamp(0.0, 1.0),
            muted,
        }
    }

    pub fn handle_command(&mut self, cmd: MixerCommand) {
        match cmd {
            MixerCommand::Play {
                cue,
                samples,
                gain,
                playback_rate,
                blend,
            } => {
                if samples.len() < OUTPUT_CHANNELS {
                    return;
                }

                let mut fade_in_total = 0u32;
                match blend {
                    BlendMode::Overlap { min_gap_ms } => {
                        let min_gap_frames =
                            (min_gap_ms as u64 * self.sample_rate as u64) / 1000;
                        if min_gap_frames > 0
                            && self
                                .voices
                                .iter()
                                .any(|v| v.cue == cue && v.age_frames < min_gap_frames)
                        {
                            return;
                        }
                    }
                    BlendMode::Crossfade { fade_ms } => {
                        let fade_frames =
                            ((fade_ms as u64 * self.sample_rate as u64) / 1000).max(1) as u32;
                        let mut fading_existing = false;
                        for v in &mut self.voices {
                            if v.cue == cue && v.fade_out_remaining.is_none() {
                                v.fade_out_remaining = Some(fade_frames);
                                v.fade_out_total = fade_frames;
                                fading_existing = true;
                            }
                        }
                        if fading_existing {
                            fade_in_total = (fade_frames / 2).max(1);
                        }
                    }
                }

                if self.voices.len() >= MAX_ACTIVE_VOICES {
                    // Drop the oldest voice to bound CPU usage under extreme spam.
                    self.voices.remove(0);
                }

                self.voices.push(ActiveVoice {
                    cue,
                    samples,
                    pos_frames: 0.0,
                    playback_rate: playback_rate.clamp(0.5, 2.0) as f64,
                    gain,
                    fade_out_remaining: None,
                    fade_out_total: 0,
                    fade_in_elapsed: 0,
                    fade_in_total,
                    age_frames: 0,
                });
            }
            MixerCommand::SetVolume(vol) => {
                self.master_volume = vol.clamp(0.0, 1.0);
            }
            MixerCommand::SetMuted(muted) => {
                self.muted = muted;
            }
        }
    }

    /// Renders `output.len() / 2` stereo interleaved frames into `output`.
    pub fn render(&mut self, output: &mut [f32]) {
        output.fill(0.0);

        let master = if self.muted { 0.0 } else { self.master_volume };
        let frames = output.len() / OUTPUT_CHANNELS;

        for voice in &mut self.voices {
            let total_frames = voice.frame_count();
            if total_frames == 0 {
                continue;
            }

            let unit_rate = (voice.playback_rate - 1.0).abs() < 1e-6;

            for f in 0..frames {
                let idx0 = voice.pos_frames as usize;
                if idx0 >= total_frames {
                    break;
                }
                if let Some(rem) = voice.fade_out_remaining
                    && rem == 0
                {
                    break;
                }

                let (l, r) = if unit_rate {
                    (voice.samples[idx0 * 2], voice.samples[idx0 * 2 + 1])
                } else {
                    let idx1 = (idx0 + 1).min(total_frames - 1);
                    let frac = (voice.pos_frames - idx0 as f64) as f32;
                    let l0 = voice.samples[idx0 * 2];
                    let r0 = voice.samples[idx0 * 2 + 1];
                    let l1 = voice.samples[idx1 * 2];
                    let r1 = voice.samples[idx1 * 2 + 1];
                    (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
                };

                let mut env = voice.gain;
                if voice.fade_in_total > 0 && voice.fade_in_elapsed < voice.fade_in_total {
                    env *= voice.fade_in_elapsed as f32 / voice.fade_in_total as f32;
                    voice.fade_in_elapsed += 1;
                }
                if let Some(rem) = &mut voice.fade_out_remaining {
                    env *= *rem as f32 / voice.fade_out_total.max(1) as f32;
                    *rem = rem.saturating_sub(1);
                }

                output[f * 2] += l * env;
                output[f * 2 + 1] += r * env;

                voice.pos_frames += voice.playback_rate;
                voice.age_frames += 1;
            }
        }

        self.voices.retain(|v| !v.is_finished());

        // Apply master volume and warm soft-clipping limiter so overlapping voices never distort.
        for s in output.iter_mut() {
            *s = soft_limit(*s * master);
        }
    }

    #[cfg(test)]
    pub fn active_voice_count(&self) -> usize {
        self.voices.len()
    }
}

/// Smooth soft-clipper: linear below `0.8`, smoothly saturating asymptotically to `±1.0`.
#[inline]
fn soft_limit(x: f32) -> f32 {
    let ax = x.abs();
    if ax <= 0.8 {
        x
    } else {
        let excess = (ax - 0.8) / 0.2;
        x.signum() * (0.8 + 0.2 * excess.tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::decode::DEFAULT_SAMPLE_RATE;

    #[test]
    fn overlap_soft_limits_multiple_loud_voices_within_unit_range() {
        let mut mixer = MixerState::new(DEFAULT_SAMPLE_RATE, 1.0, false);
        let loud = Arc::new(vec![0.9f32; 200]);

        for _ in 0..8 {
            mixer.handle_command(MixerCommand::Play {
                cue: SoundCue::CardDeal,
                samples: loud.clone(),
                gain: 1.0,
                playback_rate: 1.0,
                blend: BlendMode::Overlap { min_gap_ms: 0 },
            });
        }

        let mut buf = vec![0.0f32; 64];
        mixer.render(&mut buf);
        assert!(buf.iter().all(|&s| (-1.0..=1.0).contains(&s) && s > 0.8));
    }

    #[test]
    fn crossfade_fades_out_previous_voice_of_same_cue() {
        let mut mixer = MixerState::new(DEFAULT_SAMPLE_RATE, 1.0, false);
        let long = Arc::new(vec![0.5f32; DEFAULT_SAMPLE_RATE as usize * 2]);

        mixer.handle_command(MixerCommand::Play {
            cue: SoundCue::WinnerSpotlight,
            samples: long.clone(),
            gain: 1.0,
            playback_rate: 1.0,
            blend: BlendMode::Crossfade { fade_ms: 10 },
        });
        assert_eq!(mixer.active_voice_count(), 1);

        mixer.handle_command(MixerCommand::Play {
            cue: SoundCue::WinnerSpotlight,
            samples: long,
            gain: 1.0,
            playback_rate: 1.0,
            blend: BlendMode::Crossfade { fade_ms: 10 },
        });
        assert_eq!(mixer.active_voice_count(), 2);

        // Render 20 ms -> old voice finishes fading out, only the new voice remains.
        let mut buf = vec![0.0f32; (DEFAULT_SAMPLE_RATE as usize / 50) * 2];
        mixer.render(&mut buf);
        assert_eq!(mixer.active_voice_count(), 1);
    }

    #[test]
    fn muted_mixer_outputs_silence() {
        let mut mixer = MixerState::new(DEFAULT_SAMPLE_RATE, 1.0, true);
        mixer.handle_command(MixerCommand::Play {
            cue: SoundCue::CardFlip,
            samples: Arc::new(vec![0.8f32; 200]),
            gain: 1.0,
            playback_rate: 1.0,
            blend: BlendMode::Overlap { min_gap_ms: 0 },
        });

        let mut buf = vec![1.0f32; 64];
        mixer.render(&mut buf);
        assert!(buf.iter().all(|&s| s == 0.0));
    }
}
