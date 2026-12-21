//! Lightweight cross-platform pure-Rust audio engine backed by `cpal`
//! (native WASAPI on Windows, ALSA/PipeWire/PulseAudio on Linux, CoreAudio on macOS).
//!
//! All sound assets are decoded, resampled to the hardware device's native sample rate,
//! and sliced **once at app launch** into memory. Playback during gameplay only sends a
//! cheap `Arc<Vec<f32>>` pointer to the high-priority OS audio thread.

pub mod config;
pub mod decode;
pub mod mixer;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use rand::Rng;

pub use config::SoundCue;
use config::cue_config;
use decode::{SoundBank, build_sound_bank, resolve_assets_dir};
use mixer::{MixerCommand, MixerState};

struct VariantPicker {
    last_index: HashMap<SoundCue, usize>,
}

impl VariantPicker {
    fn new() -> Self {
        Self {
            last_index: HashMap::new(),
        }
    }

    /// Picks a random variant index in `0..count`, never repeating the immediately previous index
    /// when `count >= 2`.
    fn pick(&mut self, cue: SoundCue, count: usize) -> usize {
        if count <= 1 {
            return 0;
        }
        let mut rng = rand::rng();
        let prev = self.last_index.get(&cue).copied();
        let mut choice = rng.random_range(0..count);
        if Some(choice) == prev {
            choice = (choice + 1 + rng.random_range(0..count - 1)) % count;
        }
        self.last_index.insert(cue, choice);
        choice
    }
}

/// Application-wide sound effects engine.
///
/// Degrades gracefully to a silent no-op if no audio output device is available
/// (e.g. headless environments or unit tests).
pub struct SoundEngine {
    bank: SoundBank,
    tx: Option<Sender<MixerCommand>>,
    _stream: Option<Stream>,
    picker: RefCell<VariantPicker>,
}

impl SoundEngine {
    /// Queries the OS default audio device, decodes & slices all configured assets **once**
    /// at that device's native sample rate, and starts the native `cpal` output stream.
    pub fn new(initial_volume: f32, initial_muted: bool) -> Self {
        let Some(assets_dir) = resolve_assets_dir() else {
            eprintln!("[audio] Could not locate assets/ directory; sound effects disabled.");
            return Self::noop();
        };

        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else {
            eprintln!("[audio] No audio output device found; running muted.");
            return Self::noop();
        };

        let supported = match device.default_output_config() {
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!("[audio] Could not query default output config ({err}); running muted.");
                return Self::noop();
            }
        };

        let sample_format = supported.sample_format();
        let stream_config: StreamConfig = supported.into();
        let sample_rate = stream_config.sample_rate.0;
        let channels = stream_config.channels as usize;

        let bank = build_sound_bank(&assets_dir, sample_rate);
        if bank.is_empty() {
            return Self::noop();
        }

        let (tx, rx) = mpsc::channel::<MixerCommand>();
        let mixer = MixerState::new(sample_rate, initial_volume, initial_muted);

        let stream_result = match sample_format {
            SampleFormat::F32 => build_stream::<f32>(&device, &stream_config, channels, mixer, rx),
            SampleFormat::I16 => build_stream::<i16>(&device, &stream_config, channels, mixer, rx),
            SampleFormat::U16 => build_stream::<u16>(&device, &stream_config, channels, mixer, rx),
            other => Err(format!("Unsupported output sample format: {other:?}")),
        };

        match stream_result {
            Ok(stream) => {
                if let Err(err) = stream.play() {
                    eprintln!("[audio] Failed to start audio stream ({err}); running muted.");
                    return Self::noop();
                }
                Self {
                    bank,
                    tx: Some(tx),
                    _stream: Some(stream),
                    picker: RefCell::new(VariantPicker::new()),
                }
            }
            Err(err) => {
                eprintln!("[audio] Audio output unavailable ({err}); running muted.");
                Self::noop()
            }
        }
    }

    /// Silent no-op engine for unit tests or headless runs.
    pub fn noop() -> Self {
        Self {
            bank: SoundBank::default(),
            tx: None,
            _stream: None,
            picker: RefCell::new(VariantPicker::new()),
        }
    }

    /// Plays `cue` using a pre-decoded variant with subtle pitch/gain variation and blending.
    pub fn play(&self, cue: SoundCue) {
        let Some(tx) = self.tx.as_ref() else {
            return;
        };
        let variants = self.bank.variants(cue);
        if variants.is_empty() {
            return;
        }

        let cfg = cue_config(cue);
        let idx = self.picker.borrow_mut().pick(cue, variants.len());
        let clip = &variants[idx];

        let mut rng = rand::rng();
        let pitch_rate = if cfg.pitch_jitter > 0.0 {
            1.0 + rng.random_range(-cfg.pitch_jitter..=cfg.pitch_jitter)
        } else {
            1.0
        };
        let gain = if cfg.gain_jitter > 0.0 {
            (cfg.gain * (1.0 + rng.random_range(-cfg.gain_jitter..=cfg.gain_jitter))).max(0.0)
        } else {
            cfg.gain
        };

        let _ = tx.send(MixerCommand::Play {
            cue,
            samples: clip.samples.clone(),
            gain,
            playback_rate: pitch_rate,
            blend: cfg.blend,
        });
    }

    /// Plays all queued cues in order.
    pub fn play_all(&self, cues: impl IntoIterator<Item = SoundCue>) {
        for cue in cues {
            self.play(cue);
        }
    }

    pub fn set_volume(&self, volume: f32) {
        if let Some(tx) = self.tx.as_ref() {
            let _ = tx.send(MixerCommand::SetVolume(volume.clamp(0.0, 1.0)));
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if let Some(tx) = self.tx.as_ref() {
            let _ = tx.send(MixerCommand::SetMuted(muted));
        }
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    mut mixer: MixerState,
    rx: Receiver<MixerCommand>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let mut stereo_scratch = Vec::<f32>::with_capacity(4096);
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
                while let Ok(cmd) = rx.try_recv() {
                    mixer.handle_command(cmd);
                }
                if channels == 0 {
                    return;
                }
                let frames = output.len() / channels;
                let stereo_len = frames * 2;
                if stereo_scratch.len() != stereo_len {
                    stereo_scratch.resize(stereo_len, 0.0);
                }
                mixer.render(&mut stereo_scratch);

                match channels {
                    1 => {
                        for (f, out_sample) in output.iter_mut().enumerate().take(frames) {
                            let mono = 0.5 * (stereo_scratch[f * 2] + stereo_scratch[f * 2 + 1]);
                            *out_sample = T::from_sample(mono);
                        }
                    }
                    2 => {
                        for (dst, &src) in output.iter_mut().zip(stereo_scratch.iter()) {
                            *dst = T::from_sample(src);
                        }
                    }
                    ch => {
                        for f in 0..frames {
                            let base = f * ch;
                            output[base] = T::from_sample(stereo_scratch[f * 2]);
                            output[base + 1] = T::from_sample(stereo_scratch[f * 2 + 1]);
                            for c in 2..ch {
                                output[base + c] = T::from_sample(0.0);
                            }
                        }
                    }
                }
            },
            |err| eprintln!("[audio] Stream error: {err}"),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_picker_never_repeats_immediately_when_multiple_variants_exist() {
        let mut picker = VariantPicker::new();
        let mut prev = picker.pick(SoundCue::CardDeal, 4);
        for _ in 0..100 {
            let next = picker.pick(SoundCue::CardDeal, 4);
            assert_ne!(next, prev);
            assert!(next < 4);
            prev = next;
        }
    }
}
