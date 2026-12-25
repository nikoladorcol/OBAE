use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// 4-Band Broadcast Channel EQ settings per track (and Stereo Out):
/// - Low Shelf   @ 100 Hz
/// - Lo-Mid Bell @ 600 Hz (Q = 0.9)   (`mid_db` kept for `.obae` backwards compatibility)
/// - Hi-Mid Bell @ 3.5 kHz (Q = 0.9)  (`high_mid_db`)
/// - High Shelf  @ 15.0 kHz (Air / >12 kHz presence)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackEqSettings {
    pub enabled: bool,
    pub low_db: f32,
    pub mid_db: f32,
    #[serde(default)]
    pub high_mid_db: f32,
    pub high_db: f32,
}

impl Default for TrackEqSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            low_db: 0.0,
            mid_db: 0.0,
            high_mid_db: 0.0,
            high_db: 0.0,
        }
    }
}

impl TrackEqSettings {
    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.low_db.abs() > 0.05
                || self.mid_db.abs() > 0.05
                || self.high_mid_db.abs() > 0.05
                || self.high_db.abs() > 0.05)
    }
}

fn default_true() -> bool {
    true
}

/// One-Knob Broadcast Compressor settings per track:
/// Fixed radio broadcast ballistics:
/// - Ratio:   1 : 2.4 (2.4 : 1)
/// - Attack:  10 ms
/// - Release: 200 ms
/// Single control `amount` in `0.0 ..= 1.0` (0% = Off/Bypass, 100% = full compression).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackCompSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 0.0 (Off) ..= 1.0 (100%)
    pub amount: f32,
}

impl Default for TrackCompSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.0,
        }
    }
}

impl TrackCompSettings {
    pub const RATIO: f32 = 2.4;
    pub const ATTACK_MS: f32 = 10.0;
    pub const RELEASE_MS: f32 = 200.0;

    pub fn is_active(&self) -> bool {
        self.enabled && self.amount > 0.005
    }

    /// Maps one-knob 0..1 to threshold 0 dB .. -36 dB.
    pub fn threshold_db(&self) -> f32 {
        -36.0 * self.amount.clamp(0.0, 1.0)
    }

    /// Gentle automatic makeup gain so speech stays forward as compression increases.
    pub fn makeup_db(&self) -> f32 {
        self.amount.clamp(0.0, 1.0) * 6.5
    }
}

/// Broadcast Field-Recording Soft Limiter (`SLM`) settings per track:
/// Designed to tame raw journalist field recordings with extreme dynamics and sudden spikes
/// (mic bumps, wind pops, loud shouts vs quiet speech) so they sound smooth and broadcast-ready.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackSoftLimiterSettings {
    pub enabled: bool,
    /// Dynamics taming strength `0.0 ..= 1.0` (0.40 = Light, 0.65 = Field Voice, 0.90 = Heavy Rescue).
    pub amount: f32,
    /// Soft-limiting output ceiling in dBFS (`-12.0 ..= -0.3`, default `-1.0 dBFS`).
    pub ceiling_db: f32,
}

impl Default for TrackSoftLimiterSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.65,
            ceiling_db: -1.0,
        }
    }
}

impl TrackSoftLimiterSettings {
    pub fn is_active(&self) -> bool {
        self.enabled && self.amount > 0.005
    }
}

/// 3-stage stereo Soft Limiter DSP for wild field recordings:
/// 1) 60 Hz 1st-order subsonic/handling-rumble HPF (prevents low-end thumps from pumping the limiter)
/// 2) Smooth gated RMS/average voice leveler (reins in wide volume swings without lifting silence hiss)
/// 3) Fast soft-knee peak limiter + smooth tanh soft-clipper at `ceiling_db` (catches sudden stray spikes)
#[derive(Clone, Debug)]
pub struct TrackSoftLimiterDsp {
    sample_rate: u32,
    hpf_coeff: f64,
    hpf_prev_in_l: f64,
    hpf_prev_out_l: f64,
    hpf_prev_in_r: f64,
    hpf_prev_out_r: f64,
    lvl_env: f64,
    lvl_att: f64,
    lvl_rel: f64,
    pk_env: f64,
    pk_att: f64,
    pk_rel: f64,
    pub last_gr_db: f32,
}

impl TrackSoftLimiterDsp {
    pub fn new(sample_rate: u32) -> Self {
        let mut s = Self {
            sample_rate: 0,
            hpf_coeff: 0.99,
            hpf_prev_in_l: 0.0,
            hpf_prev_out_l: 0.0,
            hpf_prev_in_r: 0.0,
            hpf_prev_out_r: 0.0,
            lvl_env: 0.0,
            lvl_att: 0.0,
            lvl_rel: 0.0,
            pk_env: 0.0,
            pk_att: 0.0,
            pk_rel: 0.0,
            last_gr_db: 0.0,
        };
        s.set_sample_rate(sample_rate);
        s
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8000);
        if self.sample_rate == sr {
            return;
        }
        self.sample_rate = sr;
        let sr_f = sr as f64;
        // 60 Hz 1st-order high-pass filter for handling thumps / wind rumble
        let rc = 1.0 / (2.0 * PI * 60.0);
        let dt = 1.0 / sr_f;
        self.hpf_coeff = rc / (rc + dt);
        // Stage 2: Smooth speech leveler (18 ms attack, 260 ms release)
        self.lvl_att = (-1.0 / (0.018 * sr_f)).exp();
        self.lvl_rel = (-1.0 / (0.260 * sr_f)).exp();
        // Stage 3: Fast soft-knee peak catcher (0.6 ms attack, 65 ms release)
        self.pk_att = (-1.0 / (0.0006 * sr_f)).exp();
        self.pk_rel = (-1.0 / (0.065 * sr_f)).exp();
    }

    pub fn reset(&mut self) {
        self.hpf_prev_in_l = 0.0;
        self.hpf_prev_out_l = 0.0;
        self.hpf_prev_in_r = 0.0;
        self.hpf_prev_out_r = 0.0;
        self.lvl_env = 0.0;
        self.pk_env = 0.0;
        self.last_gr_db = 0.0;
    }

    #[inline]
    pub fn process_sample(&mut self, l: f64, r: f64, cfg: TrackSoftLimiterSettings) -> (f64, f64) {
        if !cfg.is_active() {
            self.last_gr_db = 0.0;
            return (l, r);
        }

        let amt = cfg.amount.clamp(0.0, 1.0) as f64;
        let ceil_db = cfg.ceiling_db.clamp(-12.0, -0.3) as f64;

        // 1) Gentle 60 Hz handling-thump HPF
        let hl = self.hpf_coeff * (self.hpf_prev_out_l + l - self.hpf_prev_in_l);
        self.hpf_prev_in_l = l;
        self.hpf_prev_out_l = hl;

        let hr = self.hpf_coeff * (self.hpf_prev_out_r + r - self.hpf_prev_in_r);
        self.hpf_prev_in_r = r;
        self.hpf_prev_out_r = hr;

        let mut ol = hl;
        let mut or = hr;

        // 2) Fast pre-leveler transient spike catcher (catches sudden mic bumps/P-pops in <1ms
        //    with fast 45ms recovery so stray bumps NEVER pump or duck the journalist's voice!)
        let det_pk = ol.abs().max(or.abs());
        let c_pk = if det_pk > self.pk_env {
            self.pk_att
        } else {
            self.pk_rel
        };
        self.pk_env = c_pk * self.pk_env + (1.0 - c_pk) * det_pk;

        let pk_db = if self.pk_env <= 1e-6 {
            -120.0
        } else {
            20.0 * self.pk_env.log10()
        };
        let pre_thresh = -8.0 - 6.0 * amt; // -8 dB (light) .. -14 dB (heavy rescue)
        let pre_diff = pk_db - pre_thresh;
        let pre_slope = 1.0 - (1.0 / 10.0);
        let pre_knee = 4.0;
        let pre_half = pre_knee * 0.5;
        let pk_gr_db = if pre_diff <= -pre_half {
            0.0
        } else if pre_diff >= pre_half {
            pre_diff * pre_slope
        } else {
            let x = pre_diff + pre_half;
            pre_slope * (x * x) / (2.0 * pre_knee)
        };
        let pk_gain = 10.0_f64.powf(-pk_gr_db / 20.0);
        ol *= pk_gain;
        or *= pk_gain;

        // 3) Smooth gated voice dynamics leveler (evens out wide speech volume swings & lifts quiet voice)
        let det_lvl = ol.abs().max(or.abs());
        let c_lvl = if det_lvl > self.lvl_env {
            self.lvl_att
        } else {
            self.lvl_rel
        };
        self.lvl_env = c_lvl * self.lvl_env + (1.0 - c_lvl) * det_lvl;

        let env_db = if self.lvl_env <= 1e-6 {
            -120.0
        } else {
            20.0 * self.lvl_env.log10()
        };

        let thresh_db = -14.0 - 14.0 * amt; // -14 dB .. -28 dB
        let ratio = 3.0 + 3.5 * amt; // 3.0:1 .. 6.5:1
        let slope = 1.0 - (1.0 / ratio);
        let knee = 10.0;
        let half_knee = knee * 0.5;
        let diff = env_db - thresh_db;

        let lvl_gr_db = if diff <= -half_knee {
            0.0
        } else if diff >= half_knee {
            diff * slope
        } else {
            let x = diff + half_knee;
            slope * (x * x) / (2.0 * knee)
        };

        // Noise-floor gate on makeup gain (fades out cleanly below -46 dB so pauses don't hiss!)
        let gate = ((env_db + 54.0) / 10.0).clamp(0.0, 1.0);
        let makeup_db = (amt * 12.0) * gate;
        let lvl_gain = 10.0_f64.powf((-lvl_gr_db + makeup_db) / 20.0);
        ol *= lvl_gain;
        or *= lvl_gain;

        // 4) Soft-saturation safety ceiling at `ceiling_db` (guarantees zero harsh digital overs)
        let ceil_lin = 10.0_f64.powf(ceil_db / 20.0);
        let soft_cap = |x: f64| -> f64 {
            let ax = x.abs();
            let knee_start = ceil_lin * 0.85;
            if ax <= knee_start {
                x
            } else {
                let headroom = (ceil_lin - knee_start).max(1e-6);
                let over = (ax - knee_start) / headroom;
                let shaped = knee_start + headroom * over.tanh();
                x.signum() * shaped.min(ceil_lin)
            }
        };
        ol = soft_cap(ol);
        or = soft_cap(or);

        self.last_gr_db = (lvl_gr_db + pk_gr_db) as f32;
        (ol, or)
    }
}

// -----------------------------------------------------------------------------
// Per-Track Broadcast Stereo Reverb (`RVB`) & Delay (`DLY`)
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReverbType {
    Short,
    Long,
}

impl Default for ReverbType {
    fn default() -> Self {
        ReverbType::Short
    }
}

impl ReverbType {
    pub fn label(self) -> &'static str {
        match self {
            ReverbType::Short => "Short",
            ReverbType::Long => "Long",
        }
    }
}

/// Per-track Broadcast Stereo Reverb (`RVB`) settings:
/// Short / Long type, Wet/Dry mix (`0.0..=1.0`), and Reverb Time (`0.2..=6.0 s`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackReverbSettings {
    pub enabled: bool,
    #[serde(default)]
    pub reverb_type: ReverbType,
    /// Wet/Dry mix (`0.0` = 100% Dry, `1.0` = 100% Wet).
    pub mix: f32,
    /// RT60 decay time in seconds (`0.2..=6.0 s`).
    pub reverb_time_secs: f32,
}

impl Default for TrackReverbSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            reverb_type: ReverbType::Short,
            mix: 0.25,
            reverb_time_secs: 1.0,
        }
    }
}

impl TrackReverbSettings {
    #[inline]
    pub fn is_active(&self) -> bool {
        self.enabled && self.mix > 0.001
    }
}

#[derive(Clone, Debug)]
struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filterstore: f64,
}

impl CombFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(16)],
            idx: 0,
            filterstore: 0.0,
        }
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.filterstore = 0.0;
    }

    #[inline]
    fn process(&mut self, input: f64, feedback: f64, damp: f64) -> f64 {
        let out = self.buf[self.idx] as f64;
        self.filterstore = out * (1.0 - damp) + self.filterstore * damp;
        if self.filterstore.abs() < 1e-24 {
            self.filterstore = 0.0;
        }
        let next = input + self.filterstore * feedback;
        self.buf[self.idx] = next as f32;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

#[derive(Clone, Debug)]
struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllpassFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(8)],
            idx: 0,
        }
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }

    #[inline]
    fn process(&mut self, input: f64) -> f64 {
        let bufout = self.buf[self.idx] as f64;
        let out = -input + bufout;
        let next = input + bufout * 0.5;
        self.buf[self.idx] = if next.abs() < 1e-24 { 0.0 } else { next as f32 };
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

/// Real-time stereo Schroeder-Moorer / Freeverb-style reverb with calibrated RT60 Reverb Time
/// and dedicated Short (Room/Studio) and Long (Hall/Plate) comb banks.
#[derive(Clone, Debug)]
pub struct TrackReverbDsp {
    sample_rate: u32,
    predelay_l: Vec<f32>,
    predelay_r: Vec<f32>,
    predelay_idx: usize,
    short_l: [CombFilter; 8],
    short_r: [CombFilter; 8],
    long_l: [CombFilter; 8],
    long_r: [CombFilter; 8],
    ap_l: [AllpassFilter; 4],
    ap_r: [AllpassFilter; 4],
}

impl TrackReverbDsp {
    const SHORT_TUNINGS: [usize; 8] = [557, 619, 691, 743, 809, 863, 919, 977];
    const LONG_TUNINGS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
    const ALLPASS_TUNINGS: [usize; 4] = [225, 341, 441, 556];
    const STEREO_SPREAD: usize = 23;

    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8000);
        let scale = sr as f64 / 44100.0;
        let sc = |n: usize| -> usize { ((n as f64 * scale).round() as usize).max(16) };
        let pd_len = ((sr as f64 * 0.030).ceil() as usize).max(32);

        Self {
            sample_rate: sr,
            predelay_l: vec![0.0; pd_len],
            predelay_r: vec![0.0; pd_len],
            predelay_idx: 0,
            short_l: std::array::from_fn(|i| CombFilter::new(sc(Self::SHORT_TUNINGS[i]))),
            short_r: std::array::from_fn(|i| {
                CombFilter::new(sc(Self::SHORT_TUNINGS[i] + Self::STEREO_SPREAD))
            }),
            long_l: std::array::from_fn(|i| CombFilter::new(sc(Self::LONG_TUNINGS[i]))),
            long_r: std::array::from_fn(|i| {
                CombFilter::new(sc(Self::LONG_TUNINGS[i] + Self::STEREO_SPREAD))
            }),
            ap_l: std::array::from_fn(|i| AllpassFilter::new(sc(Self::ALLPASS_TUNINGS[i]))),
            ap_r: std::array::from_fn(|i| {
                AllpassFilter::new(sc(Self::ALLPASS_TUNINGS[i] + 17))
            }),
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8000);
        if self.sample_rate != sr {
            *self = Self::new(sr);
        }
    }

    pub fn reset(&mut self) {
        self.predelay_l.fill(0.0);
        self.predelay_r.fill(0.0);
        self.predelay_idx = 0;
        for c in &mut self.short_l {
            c.reset();
        }
        for c in &mut self.short_r {
            c.reset();
        }
        for c in &mut self.long_l {
            c.reset();
        }
        for c in &mut self.long_r {
            c.reset();
        }
        for a in &mut self.ap_l {
            a.reset();
        }
        for a in &mut self.ap_r {
            a.reset();
        }
    }

    #[inline]
    pub fn process_sample(&mut self, l: f64, r: f64, cfg: TrackReverbSettings) -> (f64, f64) {
        let sr_f = self.sample_rate.max(8000) as f64;
        let pd_ms = match cfg.reverb_type {
            ReverbType::Short => 7.0,
            ReverbType::Long => 20.0,
        };
        let pd_samples = ((pd_ms / 1000.0) * sr_f).round() as usize;
        let pd_len = self.predelay_l.len();
        let read_idx = (self.predelay_idx + pd_len - pd_samples.min(pd_len - 1)) % pd_len;
        let in_l = self.predelay_l[read_idx] as f64;
        let in_r = self.predelay_r[read_idx] as f64;
        self.predelay_l[self.predelay_idx] = l as f32;
        self.predelay_r[self.predelay_idx] = r as f32;
        self.predelay_idx += 1;
        if self.predelay_idx >= pd_len {
            self.predelay_idx = 0;
        }

        let mono_in = (in_l + in_r) * 0.5 * 0.12;
        let rt60 = (cfg.reverb_time_secs as f64).clamp(0.15, 8.0);
        let damp = match cfg.reverb_type {
            ReverbType::Short => 0.26,
            ReverbType::Long => 0.36,
        };

        let (combs_l, combs_r) = match cfg.reverb_type {
            ReverbType::Short => (&mut self.short_l, &mut self.short_r),
            ReverbType::Long => (&mut self.long_l, &mut self.long_r),
        };

        let mut acc_l = 0.0_f64;
        let mut acc_r = 0.0_f64;
        for i in 0..8 {
            let dl = combs_l[i].buf.len() as f64 / sr_f;
            let dr = combs_r[i].buf.len() as f64 / sr_f;
            let fb_l = 10.0_f64.powf(-3.0 * dl / rt60).clamp(0.0, 0.965);
            let fb_r = 10.0_f64.powf(-3.0 * dr / rt60).clamp(0.0, 0.965);
            acc_l += combs_l[i].process(mono_in + in_l * 0.03, fb_l, damp);
            acc_r += combs_r[i].process(mono_in + in_r * 0.03, fb_r, damp);
        }

        for i in 0..4 {
            acc_l = self.ap_l[i].process(acc_l);
            acc_r = self.ap_r[i].process(acc_r);
        }

        // Calibrated studio wet level (~unity with dry) + smooth quadratic perceptual taper
        // so 1%..30% gives gentle, controllable room ambiance instead of overpowering at 3%!
        let wet_l = ((acc_l * 0.78 + acc_r * 0.22) * 0.30).clamp(-4.0, 4.0);
        let wet_r = ((acc_r * 0.78 + acc_l * 0.22) * 0.30).clamp(-4.0, 4.0);

        let m = (cfg.mix as f64).clamp(0.0, 1.0);
        let wet = m * m;
        let dry = 1.0 - wet;
        (l * dry + wet_l * wet, r * dry + wet_r * wet)
    }
}

/// Per-track Broadcast Stereo Delay (`DLY`) settings:
/// Wet/Dry mix (`0.0..=1.0`) and Delay Time (`20.0..=1500.0 ms`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackDelaySettings {
    pub enabled: bool,
    /// Wet/Dry mix (`0.0` = 100% Dry, `1.0` = 100% Wet).
    pub mix: f32,
    /// Delay time in milliseconds (`20.0..=1500.0 ms`).
    pub time_ms: f32,
}

impl Default for TrackDelaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mix: 0.25,
            time_ms: 280.0,
        }
    }
}

impl TrackDelaySettings {
    #[inline]
    pub fn is_active(&self) -> bool {
        self.enabled && self.mix > 0.001
    }
}

/// Smooth interpolated stereo broadcast delay with warm damped echo feedback.
#[derive(Clone, Debug)]
pub struct TrackDelayDsp {
    sample_rate: u32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    smoothed_delay_samples: f64,
    lp_l: f64,
    lp_r: f64,
}

impl TrackDelayDsp {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8000);
        let max_len = ((sr as f64 * 1.65).ceil() as usize).max(256);
        Self {
            sample_rate: sr,
            buf_l: vec![0.0; max_len],
            buf_r: vec![0.0; max_len],
            write_idx: 0,
            smoothed_delay_samples: (0.280 * sr as f64).min((max_len - 4) as f64),
            lp_l: 0.0,
            lp_r: 0.0,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8000);
        if self.sample_rate != sr {
            *self = Self::new(sr);
        }
    }

    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_idx = 0;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    #[inline]
    fn read_interp(buf: &[f32], write_idx: usize, delay_samples: f64) -> f64 {
        let len = buf.len();
        let d = delay_samples.clamp(1.0, (len - 2) as f64);
        let d_floor = d.floor();
        let frac = d - d_floor;
        let i0 = (write_idx + len - (d_floor as usize % len)) % len;
        let i1 = (i0 + len - 1) % len;
        let s0 = buf[i0] as f64;
        let s1 = buf[i1] as f64;
        s0 + (s1 - s0) * frac
    }

    #[inline]
    pub fn process_sample(&mut self, l: f64, r: f64, cfg: TrackDelaySettings) -> (f64, f64) {
        let sr_f = self.sample_rate.max(8000) as f64;
        let max_d = (self.buf_l.len().saturating_sub(4)) as f64;
        let target_d = ((cfg.time_ms.clamp(20.0, 1500.0) as f64 / 1000.0) * sr_f).min(max_d);
        let slew = 0.0025;
        self.smoothed_delay_samples += (target_d - self.smoothed_delay_samples) * slew;

        let d_l = self.smoothed_delay_samples;
        let d_r = (self.smoothed_delay_samples + 0.008 * sr_f).min(max_d);

        let tap_l = Self::read_interp(&self.buf_l, self.write_idx, d_l);
        let tap_r = Self::read_interp(&self.buf_r, self.write_idx, d_r);

        let lp_a = 0.45;
        self.lp_l = self.lp_l + (tap_l - self.lp_l) * lp_a;
        self.lp_r = self.lp_r + (tap_r - self.lp_r) * lp_a;
        if self.lp_l.abs() < 1e-24 {
            self.lp_l = 0.0;
        }
        if self.lp_r.abs() < 1e-24 {
            self.lp_r = 0.0;
        }

        const FB: f64 = 0.34;
        let next_l = (l + (self.lp_l * 0.85 + self.lp_r * 0.15) * FB).clamp(-4.0, 4.0);
        let next_r = (r + (self.lp_r * 0.85 + self.lp_l * 0.15) * FB).clamp(-4.0, 4.0);

        self.buf_l[self.write_idx] = next_l as f32;
        self.buf_r[self.write_idx] = next_r as f32;
        self.write_idx += 1;
        if self.write_idx >= self.buf_l.len() {
            self.write_idx = 0;
        }

        // Smooth quadratic perceptual Wet/Dry taper for fine low-mix broadcast control
        let m = (cfg.mix as f64).clamp(0.0, 1.0);
        let wet = m * m;
        let dry = 1.0 - wet;
        (l * dry + tap_l * wet, r * dry + tap_r * wet)
    }
}

// -----------------------------------------------------------------------------
// RBJ Audio EQ Cookbook Double-Precision Stereo Biquad
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct BiquadCoeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Default for BiquadCoeffs {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }
}

impl BiquadCoeffs {
    fn low_shelf(sr: f64, freq: f64, gain_db: f64, slope: f64) -> Self {
        if gain_db.abs() < 0.05 {
            return Self::default();
        }
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq / sr.max(8000.0);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = (sin_w0 / 2.0) * ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).max(0.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    fn peaking(sr: f64, freq: f64, gain_db: f64, q: f64) -> Self {
        if gain_db.abs() < 0.05 {
            return Self::default();
        }
        let sr = sr.max(8000.0);
        let f = freq.clamp(20.0, sr * 0.45);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    fn high_shelf(sr: f64, freq: f64, gain_db: f64, slope: f64) -> Self {
        if gain_db.abs() < 0.05 {
            return Self::default();
        }
        let sr = sr.max(8000.0);
        let f = freq.clamp(20.0, sr * 0.45);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = (sin_w0 / 2.0) * ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).max(0.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, x: f64, c: &BiquadCoeffs) -> f64 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Real-time / offline stereo channel strip processor (4-Band EQ + 1:2.4 One-Knob Compressor).
#[derive(Clone, Debug)]
pub struct TrackChannelDsp {
    sample_rate: u32,
    cached_eq: TrackEqSettings,
    low_c: BiquadCoeffs,
    mid_c: BiquadCoeffs,
    high_mid_c: BiquadCoeffs,
    high_c: BiquadCoeffs,
    low_l: BiquadState,
    low_r: BiquadState,
    mid_l: BiquadState,
    mid_r: BiquadState,
    high_mid_l: BiquadState,
    high_mid_r: BiquadState,
    high_l: BiquadState,
    high_r: BiquadState,

    // Compressor state (1:2.4, 10ms attack, 200ms release)
    env: f64,
    attack_coeff: f64,
    release_coeff: f64,
    pub last_gr_db: f32,

    // Broadcast Field-Recording Soft Limiter (SLM)
    slm: TrackSoftLimiterDsp,
    pub last_slm_gr_db: f32,

    // Per-Track Broadcast Brickwall Peak Limiter (LIM)
    lim_gain: f64,
    pub last_lim_gr_db: f32,

    // Per-Track Delay (DLY) & Stereo Reverb (RVB)
    delay: TrackDelayDsp,
    reverb: TrackReverbDsp,
}

impl TrackChannelDsp {
    pub fn new(sample_rate: u32) -> Self {
        let mut s = Self {
            sample_rate: 0,
            cached_eq: TrackEqSettings::default(),
            low_c: BiquadCoeffs::default(),
            mid_c: BiquadCoeffs::default(),
            high_mid_c: BiquadCoeffs::default(),
            high_c: BiquadCoeffs::default(),
            low_l: BiquadState::default(),
            low_r: BiquadState::default(),
            mid_l: BiquadState::default(),
            mid_r: BiquadState::default(),
            high_mid_l: BiquadState::default(),
            high_mid_r: BiquadState::default(),
            high_l: BiquadState::default(),
            high_r: BiquadState::default(),
            env: 0.0,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            last_gr_db: 0.0,
            slm: TrackSoftLimiterDsp::new(sample_rate),
            last_slm_gr_db: 0.0,
            lim_gain: 1.0,
            last_lim_gr_db: 0.0,
            delay: TrackDelayDsp::new(sample_rate),
            reverb: TrackReverbDsp::new(sample_rate),
        };
        s.set_sample_rate(sample_rate);
        s
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8000);
        if self.sample_rate == sr {
            return;
        }
        self.sample_rate = sr;
        let sr_f = sr as f64;
        self.attack_coeff = (-1.0 / ((TrackCompSettings::ATTACK_MS as f64 / 1000.0) * sr_f)).exp();
        self.release_coeff =
            (-1.0 / ((TrackCompSettings::RELEASE_MS as f64 / 1000.0) * sr_f)).exp();
        self.recalc_eq(self.cached_eq);
        self.slm.set_sample_rate(sr);
        self.delay.set_sample_rate(sr);
        self.reverb.set_sample_rate(sr);
    }

    pub fn reset(&mut self) {
        self.low_l.reset();
        self.low_r.reset();
        self.mid_l.reset();
        self.mid_r.reset();
        self.high_mid_l.reset();
        self.high_mid_r.reset();
        self.high_l.reset();
        self.high_r.reset();
        self.env = 0.0;
        self.last_gr_db = 0.0;
        self.slm.reset();
        self.last_slm_gr_db = 0.0;
        self.lim_gain = 1.0;
        self.last_lim_gr_db = 0.0;
        self.delay.reset();
        self.reverb.reset();
    }

    fn recalc_eq(&mut self, eq: TrackEqSettings) {
        let sr = self.sample_rate.max(8000) as f64;
        self.cached_eq = eq;
        self.low_c = BiquadCoeffs::low_shelf(sr, 100.0, eq.low_db as f64, 0.9);
        self.mid_c = BiquadCoeffs::peaking(sr, 600.0, eq.mid_db as f64, 0.9);
        self.high_mid_c = BiquadCoeffs::peaking(sr, 3500.0, eq.high_mid_db as f64, 0.9);
        self.high_c = BiquadCoeffs::high_shelf(sr, 15000.0, eq.high_db as f64, 0.85);
    }

    /// Process one stereo sample through 3-Band EQ -> 1:2.4 One-Knob Compressor.
    #[inline]
    pub fn process_sample(
        &mut self,
        l: f32,
        r: f32,
        eq: TrackEqSettings,
        comp: TrackCompSettings,
    ) -> (f32, f32) {
        self.process_sample_with_slm(l, r, eq, comp, TrackSoftLimiterSettings::default())
    }

    /// Process one stereo sample through 3-Band EQ -> 1:2.4 Comp -> Broadcast Soft Limiter (SLM).
    #[inline]
    pub fn process_sample_with_slm(
        &mut self,
        l: f32,
        r: f32,
        eq: TrackEqSettings,
        comp: TrackCompSettings,
        slm: TrackSoftLimiterSettings,
    ) -> (f32, f32) {
        self.process_sample_full(
            l,
            r,
            eq,
            comp,
            slm,
            TrackDelaySettings::default(),
            TrackReverbSettings::default(),
        )
    }

    /// Process one stereo sample through the complete per-track channel strip:
    /// 4-Band EQ -> 1:2.4 Comp -> Soft Limiter (SLM) -> Delay (DLY) -> Stereo Reverb (RVB) -> Brickwall Limiter (LIM).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process_sample_full(
        &mut self,
        l: f32,
        r: f32,
        eq: TrackEqSettings,
        comp: TrackCompSettings,
        slm: TrackSoftLimiterSettings,
        delay: TrackDelaySettings,
        reverb: TrackReverbSettings,
    ) -> (f32, f32) {
        self.process_sample_channel(
            l,
            r,
            eq,
            comp,
            slm,
            delay,
            reverb,
            MasterLimiterSettings::default(),
        )
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process_sample_channel(
        &mut self,
        l: f32,
        r: f32,
        eq: TrackEqSettings,
        comp: TrackCompSettings,
        slm: TrackSoftLimiterSettings,
        delay: TrackDelaySettings,
        reverb: TrackReverbSettings,
        limiter: MasterLimiterSettings,
    ) -> (f32, f32) {
        let mut ol = l as f64;
        let mut or = r as f64;

        // 1) 4-Band Broadcast EQ (100 Hz / 600 Hz / 3.5 kHz / 15.0 kHz)
        if eq.is_active() {
            if eq != self.cached_eq {
                self.recalc_eq(eq);
            }
            ol = self.low_l.process(ol, &self.low_c);
            or = self.low_r.process(or, &self.low_c);
            ol = self.mid_l.process(ol, &self.mid_c);
            or = self.mid_r.process(or, &self.mid_c);
            ol = self.high_mid_l.process(ol, &self.high_mid_c);
            or = self.high_mid_r.process(or, &self.high_mid_c);
            ol = self.high_l.process(ol, &self.high_c);
            or = self.high_r.process(or, &self.high_c);
        }

        // 2) One-Knob Broadcast Compressor (Ratio 1:2.4, Attack 10ms, Release 200ms)
        if comp.is_active() {
            let det = ol.abs().max(or.abs());
            let coeff = if det > self.env {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.env = coeff * self.env + (1.0 - coeff) * det;

            let env_db = if self.env <= 1e-6 {
                -120.0_f64
            } else {
                20.0 * self.env.log10()
            };

            let thresh = comp.threshold_db() as f64;
            let slope = 1.0 - (1.0 / TrackCompSettings::RATIO as f64); // 1 - 1/2.4 = 0.58333...
            let knee = 6.0_f64;
            let half_knee = knee * 0.5;
            let diff = env_db - thresh;

            let gr_db = if diff <= -half_knee {
                0.0
            } else if diff >= half_knee {
                diff * slope
            } else {
                let x = diff + half_knee;
                slope * (x * x) / (2.0 * knee)
            };

            self.last_gr_db = gr_db as f32;
            let total_db = -gr_db + comp.makeup_db() as f64;
            let gain = 10.0_f64.powf(total_db / 20.0);
            ol *= gain;
            or *= gain;
        } else {
            self.last_gr_db = 0.0;
        }

        // 3) Broadcast Field-Recording Soft Limiter (SLM)
        if slm.is_active() {
            let (sl, sr_v) = self.slm.process_sample(ol, or, slm);
            ol = sl;
            or = sr_v;
            self.last_slm_gr_db = self.slm.last_gr_db;
        } else {
            self.last_slm_gr_db = 0.0;
        }

        // 4) Broadcast Stereo Delay (DLY)
        if delay.is_active() {
            let (dl, dr) = self.delay.process_sample(ol, or, delay);
            ol = dl;
            or = dr;
        }

        // 5) Broadcast Stereo Reverb (RVB)
        if reverb.is_active() {
            let (rl, rr) = self.reverb.process_sample(ol, or, reverb);
            ol = rl;
            or = rr;
        }

        // 6) Per-Track Broadcast Brickwall Peak Limiter (LIM)
        if limiter.is_active() {
            let drive = 10.0_f64.powf(limiter.drive_db.clamp(0.0, 18.0) as f64 / 20.0);
            let ceiling = 10.0_f64.powf(limiter.ceiling_db.clamp(-12.0, 0.0) as f64 / 20.0);
            let dl = ol * drive;
            let dr = or * drive;
            let peak = dl.abs().max(dr.abs());
            let target_gain = if peak > ceiling && peak > 1e-12 {
                ceiling / peak
            } else {
                1.0
            };
            if target_gain < self.lim_gain {
                self.lim_gain = target_gain;
            } else {
                let rel_s = (limiter.release_ms.clamp(10.0, 500.0) as f64) / 1000.0;
                let rel_coeff = (-1.0 / (rel_s * self.sample_rate.max(8000) as f64)).exp();
                self.lim_gain = rel_coeff * self.lim_gain + (1.0 - rel_coeff) * target_gain;
            }
            ol = (dl * self.lim_gain).clamp(-ceiling, ceiling);
            or = (dr * self.lim_gain).clamp(-ceiling, ceiling);
            self.last_lim_gr_db = if self.lim_gain < 0.9999 {
                (-20.0 * self.lim_gain.max(1e-6).log10()) as f32
            } else {
                0.0
            };
        } else {
            self.lim_gain = 1.0;
            self.last_lim_gr_db = 0.0;
        }

        (ol as f32, or as f32)
    }
}

// -----------------------------------------------------------------------------
// Stereo Out (Master Bus) Settings & Brickwall Broadcast Limiter DSP
// -----------------------------------------------------------------------------

/// Essential broadcast brickwall peak limiter settings on the Stereo Out master bus.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MasterLimiterSettings {
    pub enabled: bool,
    /// Input drive into limiter in dB (`0.0 ..= 18.0`).
    pub drive_db: f32,
    /// Output brickwall ceiling in dBFS (`-12.0 ..= 0.0`, default `-1.0 dBFS`).
    pub ceiling_db: f32,
    /// Smooth release time in milliseconds (`10.0 ..= 500.0`, default `80 ms`).
    pub release_ms: f32,
}

impl Default for MasterLimiterSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            drive_db: 0.0,
            ceiling_db: -1.0,
            release_ms: 80.0,
        }
    }
}

impl MasterLimiterSettings {
    pub fn is_active(&self) -> bool {
        self.enabled
    }
}

/// Complete Stereo Out (Master Bus) processing strip: Volume + 3-Band EQ + 1:2.4 Comp + Limiter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MasterBusSettings {
    pub volume_db: f32,
    pub eq: TrackEqSettings,
    pub comp: TrackCompSettings,
    pub limiter: MasterLimiterSettings,
}

impl Default for MasterBusSettings {
    fn default() -> Self {
        Self {
            volume_db: 0.0,
            eq: TrackEqSettings::default(),
            comp: TrackCompSettings::default(),
            limiter: MasterLimiterSettings::default(),
        }
    }
}

impl MasterBusSettings {
    pub fn is_active(&self) -> bool {
        self.volume_db.abs() > 0.05
            || self.eq.is_active()
            || self.comp.is_active()
            || self.limiter.is_active()
    }
}

/// Real-time & offline Stereo Out Master Bus DSP processor.
/// Identical signal chain in live playback AND offline Clip List / Mixdown exports!
#[derive(Clone, Debug)]
pub struct MasterBusDsp {
    sample_rate: u32,
    channel_dsp: TrackChannelDsp,
    lim_gain: f64,
    pub last_comp_gr_db: f32,
    pub last_lim_gr_db: f32,
}

impl MasterBusDsp {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8000),
            channel_dsp: TrackChannelDsp::new(sample_rate),
            lim_gain: 1.0,
            last_comp_gr_db: 0.0,
            last_lim_gr_db: 0.0,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8000);
        if self.sample_rate != sr {
            self.sample_rate = sr;
            self.channel_dsp.set_sample_rate(sr);
        }
    }

    pub fn reset(&mut self) {
        self.channel_dsp.reset();
        self.lim_gain = 1.0;
        self.last_comp_gr_db = 0.0;
        self.last_lim_gr_db = 0.0;
    }

    /// Process one stereo sample through Stereo Out:
    /// Master Volume -> 3-Band EQ -> 1:2.4 Comp -> Brickwall Peak Limiter.
    #[inline]
    pub fn process_sample(&mut self, l: f32, r: f32, cfg: MasterBusSettings) -> (f32, f32) {
        let vol = if cfg.volume_db <= -60.0 {
            0.0_f32
        } else {
            10.0_f32.powf(cfg.volume_db / 20.0)
        };
        let mut ol = l * vol;
        let mut or = r * vol;

        // 1) Master 3-Band EQ + 1:2.4 One-Knob Compressor
        if cfg.eq.is_active() || cfg.comp.is_active() {
            let (pl, pr) = self.channel_dsp.process_sample(ol, or, cfg.eq, cfg.comp);
            ol = pl;
            or = pr;
            self.last_comp_gr_db = self.channel_dsp.last_gr_db;
        } else {
            self.last_comp_gr_db = 0.0;
        }

        // 2) Broadcast Brickwall Peak Limiter (instant zero-overshoot attack + smooth release)
        if cfg.limiter.is_active() {
            let drive = 10.0_f64.powf(cfg.limiter.drive_db.clamp(0.0, 18.0) as f64 / 20.0);
            let ceiling = 10.0_f64.powf(cfg.limiter.ceiling_db.clamp(-12.0, 0.0) as f64 / 20.0);
            let dl = ol as f64 * drive;
            let dr = or as f64 * drive;
            let peak = dl.abs().max(dr.abs());

            let target_gain = if peak > ceiling && peak > 1e-12 {
                ceiling / peak
            } else {
                1.0
            };

            if target_gain < self.lim_gain {
                // Instant brickwall attack so transients never slip past ceiling
                self.lim_gain = target_gain;
            } else {
                let rel_s = (cfg.limiter.release_ms.clamp(10.0, 500.0) as f64) / 1000.0;
                let rel_coeff = (-1.0 / (rel_s * self.sample_rate.max(8000) as f64)).exp();
                self.lim_gain = rel_coeff * self.lim_gain + (1.0 - rel_coeff) * target_gain;
            }

            let out_l = (dl * self.lim_gain).clamp(-ceiling, ceiling);
            let out_r = (dr * self.lim_gain).clamp(-ceiling, ceiling);
            self.last_lim_gr_db = if self.lim_gain < 0.9999 {
                (-20.0 * self.lim_gain.max(1e-6).log10()) as f32
            } else {
                0.0
            };
            ol = out_l as f32;
            or = out_r as f32;
        } else {
            self.lim_gain = 1.0;
            self.last_lim_gr_db = 0.0;
        }

        (ol, or)
    }
}
