//! Startup-only pure-Rust decoder and slicer for `.ogg`, `.wav`, and `.flac` assets.
//!
//! Each unique source file referenced in `audio/config.rs` is decoded **once** when the app
//! launches, resampled to stereo `44_100 Hz` `f32`, sliced into its configured `[start_ms..end_ms]`
//! ranges with click-free fades, and immediately freed.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lewton::inside_ogg::OggStreamReader;

use crate::audio::config::{ClipSpec, SoundCue, cue_config};

#[cfg(test)]
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const OUTPUT_CHANNELS: usize = 2;
const LEADING_SILENCE_THRESHOLD: f32 = 0.02;
const PRE_ATTACK_LEAD_MS: u32 = 2;

/// Pre-decoded, resampled, sliced, stereo interleaved `f32` PCM buffer ready for zero-latency playback.
#[derive(Debug, Clone)]
pub struct DecodedClip {
    pub samples: Arc<Vec<f32>>,
}

/// All pre-prepared sound banks indexed by `SoundCue`, built once at app startup.
#[derive(Debug, Default)]
pub struct SoundBank {
    clips: HashMap<SoundCue, Vec<DecodedClip>>,
}

impl SoundBank {
    pub fn variants(&self, cue: SoundCue) -> &[DecodedClip] {
        self.clips.get(&cue).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn is_empty(&self) -> bool {
        self.clips.values().all(Vec::is_empty)
    }
}

/// Raw decoded file in its native sample rate, normalized to stereo interleaved `f32`.
pub struct RawStereoAudio {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

impl RawStereoAudio {
    pub fn frame_count(&self) -> usize {
        self.samples.len() / OUTPUT_CHANNELS
    }

    #[cfg(test)]
    pub fn duration_ms(&self) -> u32 {
        if self.sample_rate == 0 {
            return 0;
        }
        ((self.frame_count() as u64 * 1000) / self.sample_rate as u64) as u32
    }
}

/// Locates the `assets/` directory (prefers `<exe_dir>/assets`, falls back to `CARGO_MANIFEST_DIR/assets`).
pub fn resolve_assets_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join("assets");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    let manifest_assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    if manifest_assets.is_dir() {
        return Some(manifest_assets);
    }
    None
}

/// Decodes and slices every clip referenced in `audio/config.rs` **once** at startup,
/// pre-resampling to `target_sample_rate` (the OS audio device's native sample rate).
/// Each unique source file is opened and decoded at most once, even if 10+ slices reference it.
pub fn build_sound_bank(assets_root: &Path, target_sample_rate: u32) -> SoundBank {
    // Group all (cue, variant_idx, spec) requests by relative file path.
    let mut by_path: HashMap<&'static str, Vec<(SoundCue, usize, ClipSpec)>> = HashMap::new();
    let mut cue_counts: HashMap<SoundCue, usize> = HashMap::new();

    for &cue in SoundCue::ALL {
        let cfg = cue_config(cue);
        cue_counts.insert(cue, cfg.variants.len());
        for (idx, &spec) in cfg.variants.iter().enumerate() {
            by_path.entry(spec.path).or_default().push((cue, idx, spec));
        }
    }

    let mut slots: HashMap<SoundCue, Vec<Option<DecodedClip>>> = cue_counts
        .into_iter()
        .map(|(cue, len)| (cue, vec![None; len]))
        .collect();

    for (rel_path, requests) in by_path {
        let full_path = assets_root.join(rel_path);
        match decode_audio_file(&full_path) {
            Ok(raw) => {
                for (cue, idx, spec) in requests {
                    let clip = slice_and_resample(&raw, spec, target_sample_rate);
                    if !clip.samples.is_empty()
                        && let Some(vec) = slots.get_mut(&cue)
                        && let Some(slot) = vec.get_mut(idx)
                    {
                        *slot = Some(clip);
                    }
                }
                // `raw` (even if 36 MB) is dropped immediately here!
            }
            Err(err) => {
                eprintln!("[audio] Failed to decode {}: {err}", full_path.display());
            }
        }
    }

    let clips = slots
        .into_iter()
        .map(|(cue, vec)| (cue, vec.into_iter().flatten().collect()))
        .collect();

    SoundBank { clips }
}

/// Decodes an `.ogg`, `.wav`, or `.flac` file into stereo interleaved `f32` samples.
pub fn decode_audio_file(path: &Path) -> Result<RawStereoAudio, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "ogg" => decode_ogg(path),
        "wav" => decode_wav(path),
        "flac" => decode_flac(path),
        other => Err(format!("Unsupported audio extension '.{other}'")),
    }
}

fn decode_ogg(path: &Path) -> Result<RawStereoAudio, String> {
    let file = File::open(path).map_err(|e| format!("open error: {e}"))?;
    let mut reader = OggStreamReader::new(BufReader::new(file))
        .map_err(|e| format!("ogg header error: {e}"))?;

    let sample_rate = reader.ident_hdr.audio_sample_rate;
    let channels = reader.ident_hdr.audio_channels as usize;
    if channels == 0 {
        return Err("ogg has 0 channels".into());
    }

    let mut stereo = Vec::new();
    while let Some(packet) = reader
        .read_dec_packet_itl()
        .map_err(|e| format!("ogg decode error: {e}"))?
    {
        append_interleaved_i16_as_stereo(&packet, channels, &mut stereo);
    }

    Ok(RawStereoAudio {
        sample_rate,
        samples: stereo,
    })
}

fn decode_wav(path: &Path) -> Result<RawStereoAudio, String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| format!("wav open error: {e}"))?;
    let spec = reader.spec();
    let channels = spec.channels as usize;
    if channels == 0 {
        return Err("wav has 0 channels".into());
    }

    let mut interleaved = Vec::new();
    match spec.sample_format {
        hound::SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                interleaved.push(sample.map_err(|e| format!("wav float sample error: {e}"))?);
            }
        }
        hound::SampleFormat::Int => {
            let max_val = (1i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            let inv = if max_val > 0.0 { 1.0 / max_val } else { 1.0 };
            for sample in reader.samples::<i32>() {
                let s = sample.map_err(|e| format!("wav int sample error: {e}"))?;
                interleaved.push((s as f32 * inv).clamp(-1.0, 1.0));
            }
        }
    }

    let mut stereo = Vec::with_capacity((interleaved.len() / channels) * OUTPUT_CHANNELS);
    append_interleaved_f32_as_stereo(&interleaved, channels, &mut stereo);

    Ok(RawStereoAudio {
        sample_rate: spec.sample_rate,
        samples: stereo,
    })
}

fn decode_flac(path: &Path) -> Result<RawStereoAudio, String> {
    let mut reader = claxon::FlacReader::open(path).map_err(|e| format!("flac open error: {e}"))?;
    let info = reader.streaminfo();
    let channels = info.channels as usize;
    if channels == 0 {
        return Err("flac has 0 channels".into());
    }

    let max_val = (1i64 << (info.bits_per_sample.saturating_sub(1))) as f32;
    let inv = if max_val > 0.0 { 1.0 / max_val } else { 1.0 };

    let mut interleaved = Vec::new();
    for sample in reader.samples() {
        let s = sample.map_err(|e| format!("flac sample error: {e}"))?;
        interleaved.push((s as f32 * inv).clamp(-1.0, 1.0));
    }

    let mut stereo = Vec::with_capacity((interleaved.len() / channels) * OUTPUT_CHANNELS);
    append_interleaved_f32_as_stereo(&interleaved, channels, &mut stereo);

    Ok(RawStereoAudio {
        sample_rate: info.sample_rate,
        samples: stereo,
    })
}

fn append_interleaved_i16_as_stereo(src: &[i16], channels: usize, dst: &mut Vec<f32>) {
    const INV_I16: f32 = 1.0 / 32768.0;
    for frame in src.chunks_exact(channels) {
        let l = frame[0] as f32 * INV_I16;
        let r = if channels >= 2 {
            frame[1] as f32 * INV_I16
        } else {
            l
        };
        dst.push(l);
        dst.push(r);
    }
}

fn append_interleaved_f32_as_stereo(src: &[f32], channels: usize, dst: &mut Vec<f32>) {
    for frame in src.chunks_exact(channels) {
        let l = frame[0];
        let r = if channels >= 2 { frame[1] } else { l };
        dst.push(l);
        dst.push(r);
    }
}

/// Extracts `[start_ms..end_ms]` from `raw`, resamples to `target_sample_rate`, and applies edge fades.
pub fn slice_and_resample(
    raw: &RawStereoAudio,
    spec: ClipSpec,
    target_sample_rate: u32,
) -> DecodedClip {
    let total_frames = raw.frame_count();
    if total_frames == 0 || raw.sample_rate == 0 || target_sample_rate == 0 {
        return DecodedClip {
            samples: Arc::new(Vec::new()),
        };
    }

    let start_frame = spec
        .start_ms
        .map(|ms| ((ms as u64 * raw.sample_rate as u64) / 1000) as usize)
        .unwrap_or(0)
        .min(total_frames);
    let end_frame = spec
        .end_ms
        .map(|ms| ((ms as u64 * raw.sample_rate as u64) / 1000) as usize)
        .unwrap_or(total_frames)
        .clamp(start_frame, total_frames);

    let slice = &raw.samples[start_frame * OUTPUT_CHANNELS..end_frame * OUTPUT_CHANNELS];
    let mut resampled = resample_stereo(slice, raw.sample_rate, target_sample_rate);

    if spec.trim_silence {
        trim_leading_silence(
            &mut resampled,
            target_sample_rate,
            LEADING_SILENCE_THRESHOLD,
            PRE_ATTACK_LEAD_MS,
        );
    }

    apply_edge_fades(
        &mut resampled,
        target_sample_rate,
        spec.fade_in_ms,
        spec.fade_out_ms,
    );

    DecodedClip {
        samples: Arc::new(resampled),
    }
}

/// Removes dead-air leading silence before the first audible transient (keeping `lead_ms`
/// of natural pre-attack) so percussive sounds like card flips hit immediately.
fn trim_leading_silence(stereo: &mut Vec<f32>, sample_rate: u32, threshold: f32, lead_ms: u32) {
    let total_frames = stereo.len() / OUTPUT_CHANNELS;
    if total_frames == 0 || sample_rate == 0 {
        return;
    }

    let Some(first_audible_frame) = (0..total_frames).find(|&f| {
        let l = stereo[f * 2].abs();
        let r = stereo[f * 2 + 1].abs();
        l >= threshold || r >= threshold
    }) else {
        return;
    };

    let lead_frames = ((lead_ms as u64 * sample_rate as u64) / 1000) as usize;
    let trim_frames = first_audible_frame.saturating_sub(lead_frames);
    if trim_frames > 0 && trim_frames < total_frames {
        stereo.drain(0..trim_frames * OUTPUT_CHANNELS);
    }
}

/// Resamples interleaved stereo PCM using Catmull-Rom cubic interpolation for clean harmonic quality.
fn resample_stereo(src: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    let src_frames = src.len() / OUTPUT_CHANNELS;
    if src_frames == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return src.to_vec();
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let dst_frames = ((src_frames as f64) / ratio).round().max(1.0) as usize;
    let mut dst = Vec::with_capacity(dst_frames * OUTPUT_CHANNELS);
    let last = src_frames - 1;

    for i in 0..dst_frames {
        let pos = i as f64 * ratio;
        let idx1 = (pos as usize).min(last);
        let idx0 = idx1.saturating_sub(1);
        let idx2 = (idx1 + 1).min(last);
        let idx3 = (idx1 + 2).min(last);
        let t = (pos - idx1 as f64) as f32;

        dst.push(catmull_rom(
            src[idx0 * 2],
            src[idx1 * 2],
            src[idx2 * 2],
            src[idx3 * 2],
            t,
        ));
        dst.push(catmull_rom(
            src[idx0 * 2 + 1],
            src[idx1 * 2 + 1],
            src[idx2 * 2 + 1],
            src[idx3 * 2 + 1],
            t,
        ));
    }

    dst
}

#[inline]
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn apply_edge_fades(stereo: &mut [f32], sample_rate: u32, fade_in_ms: u32, fade_out_ms: u32) {
    let total_frames = stereo.len() / OUTPUT_CHANNELS;
    if total_frames == 0 {
        return;
    }

    let fade_in_frames =
        (((fade_in_ms as u64 * sample_rate as u64) / 1000) as usize).min(total_frames / 2);
    for i in 0..fade_in_frames {
        let t = i as f32 / fade_in_frames as f32;
        let gain = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
        stereo[i * 2] *= gain;
        stereo[i * 2 + 1] *= gain;
    }

    let fade_out_frames =
        (((fade_out_ms as u64 * sample_rate as u64) / 1000) as usize).min(total_frames / 2);
    let fade_out_start = total_frames.saturating_sub(fade_out_frames);
    for i in 0..fade_out_frames {
        let t = 1.0 - (i as f32 / fade_out_frames as f32);
        let gain = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
        let frame = fade_out_start + i;
        stereo[frame * 2] *= gain;
        stereo[frame * 2 + 1] *= gain;
    }
}

/// Detects non-silent sound bursts `[start_ms, end_ms]` in an audio file using a 20 ms RMS window.
/// Useful for finding exact cut points in multi-sound recordings (e.g. knocks or jazz chords).
#[cfg(test)]
pub fn detect_audio_segments(
    raw: &RawStereoAudio,
    rms_threshold: f32,
    min_silence_ms: u32,
    min_segment_ms: u32,
) -> Vec<(u32, u32)> {
    let frames = raw.frame_count();
    if frames == 0 || raw.sample_rate == 0 {
        return Vec::new();
    }

    let window_ms = 20u32;
    let window_frames = ((window_ms as u64 * raw.sample_rate as u64) / 1000).max(1) as usize;
    let silence_windows = (min_silence_ms / window_ms).max(1) as usize;

    let mut active_windows = Vec::new();
    let mut start = 0;
    while start < frames {
        let end = (start + window_frames).min(frames);
        let mut sum_sq = 0.0f64;
        for f in start..end {
            let l = raw.samples[f * 2] as f64;
            let r = raw.samples[f * 2 + 1] as f64;
            sum_sq += 0.5 * (l * l + r * r);
        }
        let rms = (sum_sq / (end - start) as f64).sqrt() as f32;
        active_windows.push(rms >= rms_threshold);
        start = end;
    }

    let mut segments = Vec::new();
    let mut in_seg = false;
    let mut seg_start_win = 0usize;
    let mut last_active_win = 0usize;
    let mut quiet_run = 0usize;

    for (w, &active) in active_windows.iter().enumerate() {
        if active {
            if !in_seg {
                in_seg = true;
                seg_start_win = w;
            }
            last_active_win = w;
            quiet_run = 0;
        } else if in_seg {
            quiet_run += 1;
            if quiet_run >= silence_windows {
                let s_ms = (seg_start_win as u32 * window_ms).saturating_sub(20);
                let e_ms = ((last_active_win + 1) as u32 * window_ms + 60).min(raw.duration_ms());
                if e_ms.saturating_sub(s_ms) >= min_segment_ms {
                    segments.push((s_ms, e_ms));
                }
                in_seg = false;
            }
        }
    }

    if in_seg {
        let s_ms = (seg_start_win as u32 * window_ms).saturating_sub(20);
        let e_ms = ((last_active_win + 1) as u32 * window_ms + 60).min(raw.duration_ms());
        if e_ms.saturating_sub(s_ms) >= min_segment_ms {
            segments.push((s_ms, e_ms));
        }
    }

    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_leading_silence_removes_dead_air_while_keeping_pre_attack_ramp() {
        let sr = 48_000u32;
        let silence_frames = 4_800usize; // 100 ms silence
        let tone_frames = 480usize; // 10 ms signal
        let mut stereo = vec![0.0f32; (silence_frames + tone_frames) * 2];
        for f in silence_frames..(silence_frames + tone_frames) {
            stereo[f * 2] = 0.5;
            stereo[f * 2 + 1] = 0.5;
        }

        trim_leading_silence(&mut stereo, sr, 0.02, 2);
        let expected_lead = ((2 * sr as usize) / 1000) + tone_frames;
        assert_eq!(stereo.len() / 2, expected_lead);
    }

    #[test]
    fn all_configured_audio_assets_decode_and_slice_cleanly() {
        let assets_dir = resolve_assets_dir().expect("assets directory should exist");
        let bank = build_sound_bank(&assets_dir, DEFAULT_SAMPLE_RATE);

        for &cue in SoundCue::ALL {
            let variants = bank.variants(cue);
            assert!(
                !variants.is_empty(),
                "SoundCue::{cue:?} should have at least one decoded clip"
            );
            for clip in variants {
                assert!(
                    clip.samples.len() >= 2 && clip.samples.len() % 2 == 0,
                    "SoundCue::{cue:?} clip should be non-empty stereo PCM"
                );
                assert!(
                    clip.samples.iter().all(|s| s.is_finite()),
                    "SoundCue::{cue:?} clip contains NaN/Inf"
                );
            }
        }
    }

    /// Utility test: run `cargo test -p poker-app -- --ignored print_audio_segments --nocapture`
    /// to inspect detected sound burst `[start_ms..end_ms]` slices for multi-sound files.
    #[test]
    #[ignore]
    fn print_audio_segments() {
        let assets_dir = resolve_assets_dir().expect("assets directory should exist");
        let files = [
            ("knocks/679772__ominouswhoosh__knocking-on-wood.wav", 0.025, 160, 80),
            ("jazz/770969__nicpressley__jazz-chords-gm-approximately.wav", 0.015, 400, 400),
            ("chimes/398496__anthousai__wind-chimes-single-04.wav", 0.01, 300, 200),
            ("chimes/660863__drooler__chime-improper.flac", 0.01, 200, 100),
            ("chimes/753819__harrisonlace__pleasant_ui_trill.wav", 0.01, 200, 100),
        ];

        for (rel, thresh, min_sil, min_seg) in files {
            let raw = decode_audio_file(&assets_dir.join(rel)).expect("decode failed");
            let segs = detect_audio_segments(&raw, thresh, min_sil, min_seg);
            println!(
                "{rel}: rate={}Hz, dur={}ms, segments={:?}",
                raw.sample_rate,
                raw.duration_ms(),
                segs
            );
        }
    }
}
