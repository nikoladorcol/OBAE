pub mod project;

use crate::dsp::{
    MasterLimiterSettings, TrackCompSettings, TrackDelaySettings, TrackEqSettings,
    TrackReverbSettings, TrackSoftLimiterSettings,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

pub const DEFAULT_TRACKS: usize = 2;
pub const MAX_TRACKS: usize = 16;
pub const MIN_DB: f32 = -60.0;
pub const MAX_DB: f32 = 12.0;

#[inline]
pub fn db_to_linear(db: f32) -> f32 {
    if db <= MIN_DB {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

#[inline]
pub fn linear_to_db(lin: f32) -> f32 {
    if lin <= 0.001 {
        MIN_DB
    } else {
        (20.0 * lin.log10()).clamp(MIN_DB, MAX_DB)
    }
}

/// Format sample count strictly as HH:MM:SS and .cc (hundredths of a second)
pub fn format_timecode_parts(samples: u64, sample_rate: u32) -> (String, String) {
    let sr = sample_rate.max(1) as f64;
    let total_secs = samples as f64 / sr;
    let total_cs = (total_secs * 100.0).floor() as u64;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let secs = total_s % 60;
    let mins = (total_s / 60) % 60;
    let hrs = total_s / 3600;
    (
        format!("{:02}:{:02}:{:02}", hrs, mins, secs),
        format!(".{:02}", cs),
    )
}

pub fn format_timecode_full(samples: u64, sample_rate: u32) -> String {
    let (hms, cs) = format_timecode_parts(samples, sample_rate);
    format!("{}{}", hms, cs)
}

/// Parse HH:MM:SS(.cc) or MM:SS(.cc) or SS(.cc) into sample count
pub fn parse_timecode(input: &str, sample_rate: u32) -> Option<u64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    let total_secs: f64 = match parts.len() {
        1 => parts[0].parse::<f64>().ok()?,
        2 => {
            let m = parts[0].parse::<f64>().ok()?;
            let s = parts[1].parse::<f64>().ok()?;
            m * 60.0 + s
        }
        3 => {
            let h = parts[0].parse::<f64>().ok()?;
            let m = parts[1].parse::<f64>().ok()?;
            let s = parts[2].parse::<f64>().ok()?;
            h * 3600.0 + m * 60.0 + s
        }
        _ => return None,
    };
    if total_secs < 0.0 || !total_secs.is_finite() {
        return None;
    }
    Some((total_secs * sample_rate as f64).round() as u64)
}

/// Raw min/max peak block — ZERO smoothing so every breath, click, and consonant stands out.
#[derive(Clone, Copy, Debug, Default)]
pub struct PeakPair {
    pub min: f32,
    pub max: f32,
}

/// Multi-resolution raw peak pyramid for crisp 60-120fps monochrome waveform rendering.
#[derive(Clone, Debug)]
pub struct PeakPyramid {
    /// Block sizes: 16, 64, 256, 1024, 4096
    pub levels: Vec<(usize, Vec<PeakPair>)>,
}

impl PeakPyramid {
    pub const BLOCK_SIZES: [usize; 5] = [16, 64, 256, 1024, 4096];

    pub fn build(left: &[f32], right: Option<&[f32]>) -> Self {
        let len = left.len();
        if len == 0 {
            return Self {
                levels: Self::BLOCK_SIZES.iter().map(|&b| (b, Vec::new())).collect(),
            };
        }

        let mut levels = Vec::with_capacity(Self::BLOCK_SIZES.len());

        // Level 0: block size 16 directly from samples (take exact envelope of L and R)
        let b0 = Self::BLOCK_SIZES[0];
        let count0 = (len + b0 - 1) / b0;
        let mut l0 = Vec::with_capacity(count0);
        for chunk_idx in 0..count0 {
            let start = chunk_idx * b0;
            let end = (start + b0).min(len);
            let mut mn = f32::INFINITY;
            let mut mx = f32::NEG_INFINITY;
            if let Some(r) = right {
                for i in start..end {
                    let sl = left[i];
                    let sr = r.get(i).copied().unwrap_or(0.0);
                    let avg = 0.5 * (sl + sr);
                    // Preserve peak excursions across both channels without smoothing
                    let hi = sl.max(sr).max(avg);
                    let lo = sl.min(sr).min(avg);
                    if lo < mn {
                        mn = lo;
                    }
                    if hi > mx {
                        mx = hi;
                    }
                }
            } else {
                for &s in &left[start..end] {
                    if s < mn {
                        mn = s;
                    }
                    if s > mx {
                        mx = s;
                    }
                }
            }
            if !mn.is_finite() {
                mn = 0.0;
                mx = 0.0;
            }
            l0.push(PeakPair { min: mn, max: mx });
        }
        levels.push((b0, l0));

        // Subsequent levels: exact min/max reduction of previous level (factor 4 each step)
        for &bs in &Self::BLOCK_SIZES[1..] {
            let prev = &levels.last().unwrap().1;
            let count = (prev.len() + 3) / 4;
            let mut cur = Vec::with_capacity(count);
            for c in 0..count {
                let s = c * 4;
                let e = (s + 4).min(prev.len());
                let mut mn = f32::INFINITY;
                let mut mx = f32::NEG_INFINITY;
                for p in &prev[s..e] {
                    if p.min < mn {
                        mn = p.min;
                    }
                    if p.max > mx {
                        mx = p.max;
                    }
                }
                if !mn.is_finite() {
                    mn = 0.0;
                    mx = 0.0;
                }
                cur.push(PeakPair { min: mn, max: mx });
            }
            levels.push((bs, cur));
        }

        Self { levels }
    }

    /// Query exact raw min/max peak across `[start_sample, end_sample)`.
    pub fn query_range(
        &self,
        left: &[f32],
        right: Option<&[f32]>,
        start_sample: usize,
        end_sample: usize,
    ) -> PeakPair {
        let len = left.len();
        if start_sample >= len || start_sample >= end_sample {
            return PeakPair::default();
        }
        let end = end_sample.min(len);
        let span = end - start_sample;

        // For small spans, scan raw samples directly for 100% precision
        if span <= 64 {
            let mut mn = f32::INFINITY;
            let mut mx = f32::NEG_INFINITY;
            if let Some(r) = right {
                for i in start_sample..end {
                    let sl = left[i];
                    let sr = r.get(i).copied().unwrap_or(0.0);
                    let lo = sl.min(sr);
                    let hi = sl.max(sr);
                    if lo < mn {
                        mn = lo;
                    }
                    if hi > mx {
                        mx = hi;
                    }
                }
            } else {
                for &s in &left[start_sample..end] {
                    if s < mn {
                        mn = s;
                    }
                    if s > mx {
                        mx = s;
                    }
                }
            }
            if !mn.is_finite() {
                return PeakPair::default();
            }
            return PeakPair { min: mn, max: mx };
        }

        // Choose largest block size <= span / 2
        let mut chosen = 0;
        for (idx, (bs, _)) in self.levels.iter().enumerate() {
            if *bs <= span / 2 {
                chosen = idx;
            }
        }
        let (bs, ref data) = self.levels[chosen];
        let b_start = start_sample / bs;
        let b_end = ((end + bs - 1) / bs).min(data.len());
        let mut mn = f32::INFINITY;
        let mut mx = f32::NEG_INFINITY;
        for p in &data[b_start..b_end] {
            if p.min < mn {
                mn = p.min;
            }
            if p.max > mx {
                mx = p.max;
            }
        }
        if !mn.is_finite() {
            PeakPair::default()
        } else {
            PeakPair { min: mn, max: mx }
        }
    }
}

/// Immutable decoded audio buffer stored at the session sample rate.
#[derive(Clone, Debug)]
pub struct AudioBuffer {
    pub id: u64,
    pub name: String,
    pub sample_rate: u32,
    pub left: Vec<f32>,
    /// `None` for mono (played centered), `Some` for stereo (L/R).
    pub right: Option<Vec<f32>>,
    pub peaks: PeakPyramid,
}

impl AudioBuffer {
    pub fn new(
        id: u64,
        name: String,
        sample_rate: u32,
        left: Vec<f32>,
        right: Option<Vec<f32>>,
    ) -> Self {
        let peaks = PeakPyramid::build(&left, right.as_deref());
        Self {
            id,
            name,
            sample_rate,
            left,
            right,
            peaks,
        }
    }

    pub fn len(&self) -> u64 {
        self.left.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }

    pub fn is_stereo(&self) -> bool {
        self.right.is_some()
    }

    #[inline]
    pub fn sample_lr(&self, idx: usize) -> (f32, f32) {
        let l = self.left.get(idx).copied().unwrap_or(0.0);
        let r = match &self.right {
            Some(rv) => rv.get(idx).copied().unwrap_or(0.0),
            None => l, // Mono centered
        };
        (l, r)
    }

    #[inline]
    pub fn sample_mono_view(&self, idx: usize) -> f32 {
        let l = self.left.get(idx).copied().unwrap_or(0.0);
        match &self.right {
            Some(rv) => {
                let r = rv.get(idx).copied().unwrap_or(0.0);
                // Return larger excursion sample for crisp visual representation
                if l.abs() >= r.abs() { l } else { r }
            }
            None => l,
        }
    }
}

/// Pro Tools-style volume automation breakpoint.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutomationPoint {
    pub sample: u64,
    pub db: f32,
}

/// Per-track piecewise-linear volume automation curve (in dB, -60..-∞ to +12 dB).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AutomationCurve {
    pub points: Vec<AutomationPoint>,
}

impl AutomationCurve {
    pub fn new() -> Self {
        Self { points: Vec::new() }
    }

    pub fn db_at(&self, sample: u64) -> f32 {
        if self.points.is_empty() {
            return 0.0;
        }
        if sample <= self.points[0].sample {
            return self.points[0].db;
        }
        let last = self.points.last().unwrap();
        if sample >= last.sample {
            return last.db;
        }
        match self.points.binary_search_by_key(&sample, |p| p.sample) {
            Ok(idx) => self.points[idx].db,
            Err(idx) => {
                let p0 = self.points[idx - 1];
                let p1 = self.points[idx];
                let span = (p1.sample - p0.sample).max(1) as f64;
                let t = (sample - p0.sample) as f64 / span;
                p0.db + (p1.db - p0.db) * (t as f32)
            }
        }
    }

    #[inline]
    pub fn gain_at(&self, sample: u64) -> f32 {
        db_to_linear(self.db_at(sample))
    }

    pub fn set_point(&mut self, sample: u64, db: f32) {
        let clamped = db.clamp(MIN_DB, MAX_DB);
        // Merge if within 4 samples of an existing point
        if let Some(p) = self
            .points
            .iter_mut()
            .find(|p| p.sample.abs_diff(sample) <= 4)
        {
            p.sample = sample;
            p.db = clamped;
            self.sort_dedup();
            return;
        }
        self.points.push(AutomationPoint {
            sample,
            db: clamped,
        });
        self.sort_dedup();
    }

    pub fn remove_point_index(&mut self, idx: usize) {
        if idx < self.points.len() {
            self.points.remove(idx);
        }
    }

    pub fn sort_dedup(&mut self) {
        self.points.sort_by_key(|p| p.sample);
        self.points.dedup_by(|a, b| a.sample == b.sample);
    }

    /// Pro Tools-style +/- 1 dB selection nudge:
    /// Creates 4 breakpoints with a short click-free ramp (e.g. 10ms) at Start and End,
    /// and shifts all points inside the plateau by `delta_db`.
    pub fn nudge_selection(&mut self, start: u64, end: u64, delta_db: f32, ramp_samples: u64) {
        if end <= start {
            return;
        }
        let span = end - start;
        let ramp = ramp_samples.min(span / 4).max(1);
        let inner_start = start + ramp;
        let inner_end = end - ramp;

        let db_outer_start = self.db_at(start);
        let db_inner_start = self.db_at(inner_start);
        let db_inner_end = self.db_at(inner_end);
        let db_outer_end = self.db_at(end);

        // Ensure outer anchors exist (preserve curve outside selection)
        let has_outer_start = self
            .points
            .iter()
            .any(|p| p.sample.abs_diff(start) <= 8);
        let has_outer_end = self
            .points
            .iter()
            .any(|p| p.sample.abs_diff(end) <= 8);
        let has_inner_start = self
            .points
            .iter()
            .any(|p| p.sample.abs_diff(inner_start) <= 8);
        let has_inner_end = self
            .points
            .iter()
            .any(|p| p.sample.abs_diff(inner_end) <= 8);

        // Shift existing interior points first
        for p in &mut self.points {
            if p.sample >= inner_start.saturating_sub(8) && p.sample <= inner_end + 8 {
                p.db = (p.db + delta_db).clamp(MIN_DB, MAX_DB);
            }
        }

        if !has_outer_start {
            self.points.push(AutomationPoint {
                sample: start,
                db: db_outer_start,
            });
        }
        if !has_inner_start {
            self.points.push(AutomationPoint {
                sample: inner_start,
                db: (db_inner_start + delta_db).clamp(MIN_DB, MAX_DB),
            });
        }
        if !has_inner_end {
            self.points.push(AutomationPoint {
                sample: inner_end,
                db: (db_inner_end + delta_db).clamp(MIN_DB, MAX_DB),
            });
        }
        if !has_outer_end {
            self.points.push(AutomationPoint {
                sample: end,
                db: db_outer_end,
            });
        }

        self.sort_dedup();
    }

    /// QEP Fade In (I): Linear ramp from -∞ (MIN_DB) at `start` to existing/0 dB at `end`.
    pub fn apply_fade_in(&mut self, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let target_end_db = self.db_at(end).max(-6.0).min(MAX_DB);
        let target_end_db = if target_end_db <= MIN_DB + 1.0 {
            0.0
        } else {
            target_end_db
        };
        let outer_before = self.db_at(start);
        self.points
            .retain(|p| p.sample < start || p.sample > end);
        if start > 4 {
            self.points.push(AutomationPoint {
                sample: start - 1,
                db: outer_before,
            });
        }
        self.points.push(AutomationPoint {
            sample: start,
            db: MIN_DB,
        });
        self.points.push(AutomationPoint {
            sample: end,
            db: target_end_db,
        });
        self.sort_dedup();
    }

    /// QEP Fade Out (O): Linear ramp from existing/0 dB at `start` to -∞ (MIN_DB) at `end`.
    pub fn apply_fade_out(&mut self, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let start_db = self.db_at(start);
        let start_db = if start_db <= MIN_DB + 1.0 {
            0.0
        } else {
            start_db
        };
        let outer_after = self.db_at(end);
        self.points
            .retain(|p| p.sample < start || p.sample > end);
        self.points.push(AutomationPoint {
            sample: start,
            db: start_db,
        });
        self.points.push(AutomationPoint {
            sample: end,
            db: MIN_DB,
        });
        self.points.push(AutomationPoint {
            sample: end + 1,
            db: outer_after,
        });
        self.sort_dedup();
    }

    /// Shift automation points left after a ripple deletion of `[start, end)`.
    pub fn ripple_delete(&mut self, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let delta = end - start;
        self.points
            .retain(|p| p.sample < start || p.sample >= end);
        for p in &mut self.points {
            if p.sample >= end {
                p.sample -= delta;
            }
        }
        self.sort_dedup();
    }

    /// Shift automation points right after inserting `len` samples at `pos`.
    pub fn insert_gap(&mut self, pos: u64, len: u64) {
        if len == 0 {
            return;
        }
        for p in &mut self.points {
            if p.sample >= pos {
                p.sample += len;
            }
        }
    }

    /// Crop automation to `[start, end)` and shift left by `start`.
    pub fn crop(&mut self, start: u64, end: u64) {
        let db_s = self.db_at(start);
        let db_e = self.db_at(end);
        self.points
            .retain(|p| p.sample >= start && p.sample <= end);
        for p in &mut self.points {
            p.sample -= start;
        }
        self.set_point(0, db_s);
        self.set_point(end.saturating_sub(start), db_e);
        self.sort_dedup();
    }
}

/// Evaluate a Logic-style clip fade curve over normalized progress `u` in `[0.0, 1.0]`.
/// - `curve == 0.0`: straight linear ramp (`u`)
/// - `curve > 0.0` (up to `+1.0`): convex / logarithmic arc (bows UPWARD above diagonal)
/// - `curve < 0.0` (down to `-1.0`): concave / exponential arc (bows DOWNWARD below diagonal)
#[inline]
pub fn eval_fade_curve(u: f32, curve: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    let c = curve.clamp(-1.0, 1.0);
    if c.abs() < 1e-4 {
        return u;
    }
    let exp = 2.0_f32.powf(-c * 2.2);
    u.powf(exp)
}

fn default_true() -> bool {
    true
}

/// Non-destructive Clip-Based Processing settings stored directly on each `TrackClip`:
/// Per-clip Pan, 4-Band EQ, One-Knob 1:2.4 Compressor, Stereo Delay (DLY), and Stereo Reverb (RVB).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipFxSettings {
    /// Master bypass switch for this clip's FX chain (right-click the `FX` badge to toggle ON/OFF).
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub eq: TrackEqSettings,
    #[serde(default)]
    pub comp: TrackCompSettings,
    #[serde(default)]
    pub delay: TrackDelaySettings,
    #[serde(default)]
    pub reverb: TrackReverbSettings,
}

impl Default for ClipFxSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            pan: 0.0,
            eq: TrackEqSettings::default(),
            comp: TrackCompSettings::default(),
            delay: TrackDelaySettings::default(),
            reverb: TrackReverbSettings::default(),
        }
    }
}

impl ClipFxSettings {
    /// True if at least one individual FX parameter/module is configured on this clip
    /// (regardless of whether the master Clip FX bypass `enabled` is currently ON or OFF).
    #[inline]
    pub fn has_any_configured(&self) -> bool {
        self.pan.abs() > 0.005
            || self.eq.is_active()
            || self.comp.is_active()
            || self.delay.is_active()
            || self.reverb.is_active()
    }

    #[inline]
    pub fn has_dsp(&self) -> bool {
        self.enabled
            && (self.eq.is_active()
                || self.comp.is_active()
                || self.delay.is_active()
                || self.reverb.is_active())
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.enabled && self.has_any_configured()
    }
}

/// A non-destructive audio region placed on a track.
#[derive(Clone, Debug)]
pub struct TrackClip {
    pub id: u64,
    pub name: String,
    pub source: Arc<AudioBuffer>,
    pub timeline_start: u64,
    pub source_offset: u64,
    pub length: u64,
    /// Per-clip linear gain (used e.g. by Peak Normalize).
    pub gain_linear: f32,
    /// Fade-in length in samples at clip start (micro-crossfade or user corner fade).
    pub fade_in_samples: u64,
    /// Fade-out length in samples at clip end (micro-crossfade or user corner fade).
    pub fade_out_samples: u64,
    /// Fade-in curve shape (`-1.0` concave .. `0.0` linear .. `+1.0` convex).
    pub fade_in_curve: f32,
    /// Fade-out curve shape (`-1.0` concave .. `0.0` linear .. `+1.0` convex).
    pub fade_out_curve: f32,
    /// True when `fade_in_samples` was auto-applied from a clip overlap (live-updates as clips move).
    pub auto_fade_in: bool,
    /// True when `fade_out_samples` was auto-applied from a clip overlap (live-updates as clips move).
    pub auto_fade_out: bool,
    /// Optional Clip Group ID synchronizing move/delete/duplicate across multiple clips & tracks.
    pub group_id: Option<u64>,
    /// Non-destructive per-clip mute (`Option+M` macOS / `Alt+M` Windows).
    pub muted: bool,
    /// Non-destructive Clip-Based Processing (Pan, EQ, CMP, DLY, RVB).
    pub fx: ClipFxSettings,
}

impl TrackClip {
    #[inline]
    pub fn timeline_end(&self) -> u64 {
        self.timeline_start + self.length
    }

    /// Combined fade-in / fade-out linear envelope `[0.0, 1.0]` at sample offset `rel` within clip.
    #[inline]
    pub fn fade_gain_at_rel(&self, rel: u64) -> f32 {
        let mut env = 1.0_f32;
        if self.fade_in_samples > 0 && rel < self.fade_in_samples {
            let u = rel as f32 / self.fade_in_samples as f32;
            env *= eval_fade_curve(u, self.fade_in_curve);
        }
        if self.fade_out_samples > 0 && self.length > rel {
            let dist_end = self.length - rel;
            if dist_end < self.fade_out_samples {
                let u = dist_end as f32 / self.fade_out_samples as f32;
                env *= eval_fade_curve(u, self.fade_out_curve);
            }
        }
        env
    }

    #[inline]
    pub fn sample_lr_at_timeline(&self, timeline_pos: u64) -> Option<(f32, f32)> {
        if self.muted || timeline_pos < self.timeline_start || timeline_pos >= self.timeline_end() {
            return None;
        }
        let rel = timeline_pos - self.timeline_start;
        let src_idx = (self.source_offset + rel) as usize;
        let (mut l, mut r) = self.source.sample_lr(src_idx);

        let env = self.gain_linear * self.fade_gain_at_rel(rel);
        l *= env;
        r *= env;
        Some((l, r))
    }
}

/// One of the 4 QEP tracks.
/// Smooth broadcast balance pan gains `(left_gain, right_gain)` for `pan` in `-1.0..=1.0`.
/// Unity `(1.0, 1.0)` at exact center (`0.0`), smooth cosine attenuation on the opposite channel.
#[inline]
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    if p.abs() < 1e-4 {
        return (1.0, 1.0);
    }
    let l = (p.max(0.0) * std::f32::consts::FRAC_PI_2).cos();
    let r = ((-p).max(0.0) * std::f32::consts::FRAC_PI_2).cos();
    (l, r)
}

#[derive(Clone, Debug)]
pub struct Track {
    #[allow(dead_code)]
    pub index: usize,
    pub name: String,
    pub clips: Vec<TrackClip>,
    pub automation: AutomationCurve,
    pub volume_db: f32,
    /// Per-track stereo pan (`-1.0` = L100, `0.0` = Center, `+1.0` = R100).
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub arm: bool,
    pub sync: bool,
    /// 0-based hardware input channel index on the audio interface (e.g. 0 = In 1).
    pub input_channel: usize,
    /// `false` = Mono (single channel), `true` = Stereo pair (`input_channel` & `input_channel + 1`).
    pub input_stereo: bool,
    /// `true` = Capture system/PC output loopback (excluding OBAE's own playback), always Stereo.
    pub input_loopback: bool,
    /// Per-track 4-Band Broadcast EQ.
    pub eq: TrackEqSettings,
    /// Per-track One-Knob Compressor (1:2.4, 10ms attack, 200ms release).
    pub comp: TrackCompSettings,
    /// Per-track Broadcast Field-Recording Soft Limiter (SLM).
    pub slm: TrackSoftLimiterSettings,
    /// Per-track Broadcast Brickwall Limiter (LIM).
    pub limiter: MasterLimiterSettings,
    /// Per-track Broadcast Stereo Reverb (RVB).
    pub reverb: TrackReverbSettings,
    /// Per-track Broadcast Stereo Delay (DLY).
    pub delay: TrackDelaySettings,
    /// Compact header mode showing only Track Name, R/M/S, Input, and Volume.
    pub minimal_view: bool,
}

impl Track {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            name: format!("Track {}", index + 1),
            clips: Vec::new(),
            automation: AutomationCurve::new(),
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            arm: false, // Unarmed by default so Input Meter stays silent until a track is armed
            sync: false,
            input_channel: index, // T1->In1, T2->In2, ... (clamped to device channels)
            input_stereo: false,
            input_loopback: false,
            eq: TrackEqSettings::default(),
            comp: TrackCompSettings::default(),
            slm: TrackSoftLimiterSettings::default(),
            limiter: MasterLimiterSettings::default(),
            reverb: TrackReverbSettings::default(),
            delay: TrackDelaySettings::default(),
            minimal_view: false,
        }
    }

    pub fn end_sample(&self) -> u64 {
        self.clips
            .iter()
            .map(|c| c.timeline_end())
            .max()
            .unwrap_or(0)
    }

    pub fn sort_clips(&mut self) {
        self.clips.sort_by_key(|c| c.timeline_start);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub id: u64,
    pub sample: u64,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct ClipListItem {
    pub id: u64,
    pub name: String,
    pub buffer: Arc<AudioBuffer>,
    #[allow(dead_code)]
    pub source_path: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordMode {
    #[default]
    Overwrite,
    Insert,
}
