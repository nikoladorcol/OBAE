mod loopback;

use crate::audio::loopback::{LoopbackStream, RecTxArray};
use crate::dsp::{
    MasterBusDsp, MasterBusSettings, MasterLimiterSettings, TrackChannelDsp, TrackCompSettings,
    TrackDelaySettings, TrackEqSettings, TrackReverbSettings, TrackSoftLimiterSettings,
};
use crate::model::project::Project;
use crate::model::{
    db_to_linear, pan_gains, AudioBuffer, AutomationCurve, RecordMode, TrackClip, MAX_TRACKS,
};
use arc_swap::ArcSwap;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

/// Immutable snapshot of the 4-track timeline swapped lock-free into the audio thread.
#[derive(Clone)]
pub struct PlaybackTrack {
    pub clips: Vec<TrackClip>,
    pub automation: AutomationCurve,
    pub volume_linear: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub eq: TrackEqSettings,
    pub comp: TrackCompSettings,
    pub slm: TrackSoftLimiterSettings,
    pub limiter: MasterLimiterSettings,
    pub delay: TrackDelaySettings,
    pub reverb: TrackReverbSettings,
}

#[derive(Clone)]
pub struct PlaybackGraph {
    pub sample_rate: u32,
    pub tracks: Vec<PlaybackTrack>,
    pub any_solo: bool,
    pub master_mute: bool,
    pub master: MasterBusSettings,
    pub content_end: u64,
    pub micro_crossfade_samples: u64,
}

impl PlaybackGraph {
    pub fn from_project(project: &Project) -> Self {
        let any_solo = project.tracks.iter().any(|t| t.solo);
        let tracks = project
            .tracks
            .iter()
            .map(|t| PlaybackTrack {
                clips: t.clips.clone(),
                automation: t.automation.clone(),
                volume_linear: db_to_linear(t.volume_db),
                pan: t.pan,
                mute: t.mute,
                solo: t.solo,
                eq: t.eq,
                comp: t.comp,
                slm: t.slm,
                limiter: t.limiter,
                delay: t.delay,
                reverb: t.reverb,
            })
            .collect();
        Self {
            sample_rate: project.sample_rate,
            tracks,
            any_solo,
            master_mute: project.master_mute,
            master: project.master,
            content_end: project.content_end(),
            micro_crossfade_samples: project.micro_crossfade_samples(),
        }
    }

    #[inline]
    pub fn sample_track_raw(&self, idx: usize, pos: u64) -> (f32, f32) {
        let tr = &self.tracks[idx];
        let mut tl = 0.0_f32;
        let mut tr_s = 0.0_f32;
        let mut hit = false;
        for c in &tr.clips {
            if pos >= c.timeline_start && pos < c.timeline_end() {
                if let Some((cl, cr)) = c.sample_lr_at_timeline(pos) {
                    tl += cl;
                    tr_s += cr;
                    hit = true;
                }
            } else if c.timeline_start > pos {
                break;
            }
        }
        if hit {
            let g = tr.automation.gain_at(pos) * tr.volume_linear;
            let (pl, pr) = pan_gains(tr.pan);
            (tl * g * pl, tr_s * g * pr)
        } else {
            (0.0, 0.0)
        }
    }

    #[inline]
    pub fn sample_track_with_clip_fx(
        &self,
        idx: usize,
        pos: u64,
        clip_slots: &mut [(u64, TrackChannelDsp); 2],
    ) -> (f32, f32) {
        let tr = &self.tracks[idx];
        let mut tl = 0.0_f32;
        let mut tr_s = 0.0_f32;
        let mut hit = false;
        let mut active_slot_idx = 0usize;
        for c in &tr.clips {
            if pos >= c.timeline_start && pos < c.timeline_end() {
                if let Some((mut cl, mut cr)) = c.sample_lr_at_timeline(pos) {
                    if c.fx.is_active() {
                        if c.fx.pan.abs() > 0.005 {
                            let (cpl, cpr) = pan_gains(c.fx.pan);
                            cl *= cpl;
                            cr *= cpr;
                        }
                        if c.fx.has_dsp() {
                            let slot = if clip_slots[0].0 == c.id {
                                0
                            } else if clip_slots[1].0 == c.id {
                                1
                            } else {
                                let s = active_slot_idx.min(1);
                                clip_slots[s].0 = c.id;
                                clip_slots[s].1.reset();
                                s
                            };
                            active_slot_idx = (active_slot_idx + 1).min(1);
                            let (dl, dr) = clip_slots[slot].1.process_sample_full(
                                cl,
                                cr,
                                c.fx.eq,
                                c.fx.comp,
                                TrackSoftLimiterSettings::default(),
                                c.fx.delay,
                                c.fx.reverb,
                            );
                            cl = dl;
                            cr = dr;
                        }
                    }
                    tl += cl;
                    tr_s += cr;
                    hit = true;
                }
            } else if c.timeline_start > pos {
                break;
            }
        }
        if hit {
            let g = tr.automation.gain_at(pos) * tr.volume_linear;
            let (pl, pr) = pan_gains(tr.pan);
            (tl * g * pl, tr_s * g * pr)
        } else {
            (0.0, 0.0)
        }
    }

    #[inline]
    pub fn sample_mix_with_dsp(
        &self,
        pos_f: f64,
        muted_mask: u32,
        dsp: &mut [TrackChannelDsp],
        clip_dsp: &mut [[(u64, TrackChannelDsp); 2]],
    ) -> (f32, f32) {
        if self.master_mute || pos_f < 0.0 {
            return (0.0, 0.0);
        }
        let i0 = pos_f.floor() as u64;
        let frac = (pos_f - i0 as f64) as f32;
        let interp = frac >= 1e-5;

        let mut out_l = 0.0_f32;
        let mut out_r = 0.0_f32;

        for (idx, tr) in self.tracks.iter().enumerate() {
            if (muted_mask & (1_u32 << idx)) != 0 {
                if idx < dsp.len() {
                    dsp[idx].last_gr_db = 0.0;
                    dsp[idx].last_slm_gr_db = 0.0;
                    dsp[idx].last_lim_gr_db = 0.0;
                }
                continue;
            }
            if tr.mute || (self.any_solo && !tr.solo) {
                if idx < dsp.len() {
                    dsp[idx].last_gr_db = 0.0;
                    dsp[idx].last_slm_gr_db = 0.0;
                    dsp[idx].last_lim_gr_db = 0.0;
                }
                continue;
            }

            let has_clip_fx = tr.clips.iter().any(|c| c.fx.is_active());
            let (mut tl, mut tr_s) = if has_clip_fx && idx < clip_dsp.len() {
                self.sample_track_with_clip_fx(idx, i0, &mut clip_dsp[idx])
            } else {
                let (mut s_l, mut s_r) = self.sample_track_raw(idx, i0);
                if interp {
                    let (l1, r1) = self.sample_track_raw(idx, i0 + 1);
                    s_l += (l1 - s_l) * frac;
                    s_r += (r1 - s_r) * frac;
                }
                (s_l, s_r)
            };

            if idx < dsp.len()
                && (tr.eq.is_active()
                    || tr.comp.is_active()
                    || tr.slm.is_active()
                    || tr.limiter.is_active()
                    || tr.delay.is_active()
                    || tr.reverb.is_active())
            {
                let (pl, pr) = dsp[idx].process_sample_channel(
                    tl,
                    tr_s,
                    tr.eq,
                    tr.comp,
                    tr.slm,
                    tr.delay,
                    tr.reverb,
                    tr.limiter,
                );
                tl = pl;
                tr_s = pr;
            } else if idx < dsp.len() {
                dsp[idx].last_gr_db = 0.0;
                dsp[idx].last_slm_gr_db = 0.0;
                dsp[idx].last_lim_gr_db = 0.0;
            }

            out_l += tl;
            out_r += tr_s;
        }
        // Keep floating-point headroom unclamped so +dB overs register accurately on the meter;
        // final DAC output is clamped safely right before writing to hardware frames.
        (out_l, out_r)
    }

    #[inline]
    pub fn sample_mix_interp_raw(&self, pos_f: f64, muted_mask: u32) -> (f32, f32) {
        if self.master_mute || pos_f < 0.0 {
            return (0.0, 0.0);
        }
        let i0 = pos_f.floor() as u64;
        let frac = (pos_f - i0 as f64) as f32;
        let interp = frac >= 1e-5;
        let mut out_l = 0.0_f32;
        let mut out_r = 0.0_f32;
        for (idx, tr) in self.tracks.iter().enumerate() {
            if (muted_mask & (1 << idx)) != 0 || tr.mute || (self.any_solo && !tr.solo) {
                continue;
            }
            let (mut tl, mut tr_s) = self.sample_track_raw(idx, i0);
            if interp {
                let (l1, r1) = self.sample_track_raw(idx, i0 + 1);
                tl += (l1 - tl) * frac;
                tr_s += (r1 - tr_s) * frac;
            }
            out_l += tl;
            out_r += tr_s;
        }
        // Keep floating-point headroom unclamped so +dB overs register accurately on the meter;
        // final DAC output is clamped safely right before writing to hardware frames.
        (out_l, out_r)
    }
}

#[derive(Clone)]
pub enum TransportCommand {
    Stop,
    PauseToggle,
    PlayNormal {
        from: u64,
        loop_range: Option<(u64, u64)>,
    },
    PlaySelection {
        start: u64,
        end: u64,
        loop_enabled: bool,
    },
    PlayOverSelection {
        pre_start: u64,
        sel_start: u64,
        sel_end: u64,
        post_end: u64,
        loop_enabled: bool,
    },
    PlayRange {
        start: u64,
        end: u64,
        loop_enabled: bool,
    },
    PlayScrub {
        from: u64,
        speed: f32,
    },
    PlayClipPreview {
        buffer: Arc<AudioBuffer>,
    },
    StartRecord {
        from: u64,
        /// Bitmask of all armed tracks (bit 0..15 -> Track 1..16).
        armed_mask: u32,
        mode: RecordMode,
        punch_in_marker: Option<u64>,
    },
    Seek(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportStatus {
    Stopped,
    Playing,
    Paused,
    RecordingPreRoll,
    Recording,
    ClipPreview,
}

impl TransportStatus {
    fn to_u32(self) -> u32 {
        match self {
            TransportStatus::Stopped => 0,
            TransportStatus::Playing => 1,
            TransportStatus::Paused => 2,
            TransportStatus::RecordingPreRoll => 3,
            TransportStatus::Recording => 4,
            TransportStatus::ClipPreview => 5,
        }
    }

    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => TransportStatus::Playing,
            2 => TransportStatus::Paused,
            3 => TransportStatus::RecordingPreRoll,
            4 => TransportStatus::Recording,
            5 => TransportStatus::ClipPreview,
            _ => TransportStatus::Stopped,
        }
    }
}

/// Lock-free atomic state shared between RT audio threads and UI thread.
pub struct SharedAudioState {
    pub playhead_samples: AtomicU64,
    pub status: AtomicU32,
    pub recording_active: AtomicBool,
    pub record_start_sample: AtomicU64,
    pub master_peak_l: AtomicU32,
    pub master_peak_r: AtomicU32,
    pub input_peak_l: AtomicU32,
    pub input_peak_r: AtomicU32,
    pub input_monitor_enabled: AtomicBool,
    pub input_sample_rate: AtomicU32,
    pub loopback_sample_rate: AtomicU32,
    pub output_sample_rate: AtomicU32,
    pub project_sample_rate: AtomicU32,
    /// Actual hardware channel count of the active input audio interface.
    pub input_channel_count: AtomicU32,
    /// Per-track arm state & input routing (up to MAX_TRACKS = 6, read lock-free in RT input/loopback callbacks).
    pub track_armed: [AtomicBool; MAX_TRACKS],
    pub track_input_channel: [AtomicU32; MAX_TRACKS],
    pub track_input_stereo: [AtomicBool; MAX_TRACKS],
    pub track_input_loopback: [AtomicBool; MAX_TRACKS],
    /// Live compressor, Soft Limiter, and Brickwall Limiter Gain Reduction (positive dB value) per track.
    pub track_gr_db: [AtomicU32; MAX_TRACKS],
    pub track_slm_gr_db: [AtomicU32; MAX_TRACKS],
    pub track_lim_gr_db: [AtomicU32; MAX_TRACKS],
    /// Live Stereo Out master compressor & limiter Gain Reduction (positive dB).
    pub master_comp_gr_db: AtomicU32,
    pub master_lim_gr_db: AtomicU32,
    /// Live dynamic loop / selection bounds read lock-free in the RT audio callback so
    /// resizing or moving the selection updates active loops immediately!
    pub live_loop_enabled: AtomicBool,
    pub live_sel_start: AtomicU64,
    pub live_sel_end: AtomicU64,
}

impl SharedAudioState {
    pub(crate) fn new() -> Self {
        Self {
            playhead_samples: AtomicU64::new(0),
            status: AtomicU32::new(TransportStatus::Stopped.to_u32()),
            recording_active: AtomicBool::new(false),
            record_start_sample: AtomicU64::new(0),
            master_peak_l: AtomicU32::new(0),
            master_peak_r: AtomicU32::new(0),
            input_peak_l: AtomicU32::new(0),
            input_peak_r: AtomicU32::new(0),
            input_monitor_enabled: AtomicBool::new(false),
            input_sample_rate: AtomicU32::new(48000),
            loopback_sample_rate: AtomicU32::new(48000),
            output_sample_rate: AtomicU32::new(48000),
            project_sample_rate: AtomicU32::new(48000),
            input_channel_count: AtomicU32::new(2),
            track_armed: std::array::from_fn(|_| AtomicBool::new(false)),
            track_input_channel: std::array::from_fn(|i| AtomicU32::new(i as u32)),
            track_input_stereo: std::array::from_fn(|_| AtomicBool::new(false)),
            track_input_loopback: std::array::from_fn(|_| AtomicBool::new(false)),
            track_gr_db: std::array::from_fn(|_| AtomicU32::new(0)),
            track_slm_gr_db: std::array::from_fn(|_| AtomicU32::new(0)),
            track_lim_gr_db: std::array::from_fn(|_| AtomicU32::new(0)),
            master_comp_gr_db: AtomicU32::new(0),
            master_lim_gr_db: AtomicU32::new(0),
            live_loop_enabled: AtomicBool::new(false),
            live_sel_start: AtomicU64::new(0),
            live_sel_end: AtomicU64::new(0),
        }
    }

    /// Sync current selection & loop toggle lock-free into the RT audio thread every frame.
    pub fn sync_live_loop(&self, project: &Project) {
        let s = project.sel_start.min(project.sel_end);
        let e = project.sel_start.max(project.sel_end);
        self.live_loop_enabled
            .store(project.loop_enabled, Ordering::Relaxed);
        self.live_sel_start.store(s, Ordering::Relaxed);
        self.live_sel_end.store(e, Ordering::Relaxed);
    }

    pub fn get_track_gr_db(&self, track_idx: usize) -> f32 {
        if track_idx >= MAX_TRACKS {
            return 0.0;
        }
        f32::from_bits(self.track_gr_db[track_idx].load(Ordering::Relaxed))
    }

    pub fn get_track_slm_gr_db(&self, track_idx: usize) -> f32 {
        if track_idx >= MAX_TRACKS {
            return 0.0;
        }
        f32::from_bits(self.track_slm_gr_db[track_idx].load(Ordering::Relaxed))
    }

    pub fn get_track_lim_gr_db(&self, track_idx: usize) -> f32 {
        if track_idx >= MAX_TRACKS {
            return 0.0;
        }
        f32::from_bits(self.track_lim_gr_db[track_idx].load(Ordering::Relaxed))
    }

    pub fn get_master_comp_gr_db(&self) -> f32 {
        f32::from_bits(self.master_comp_gr_db.load(Ordering::Relaxed))
    }

    pub fn get_master_lim_gr_db(&self) -> f32 {
        f32::from_bits(self.master_lim_gr_db.load(Ordering::Relaxed))
    }

    pub fn sync_track_routing(&self, project: &Project) {
        for i in 0..MAX_TRACKS {
            if let Some(t) = project.tracks.get(i) {
                self.track_armed[i].store(t.arm, Ordering::Relaxed);
                self.track_input_channel[i].store(t.input_channel as u32, Ordering::Relaxed);
                self.track_input_stereo[i]
                    .store(t.input_stereo || t.input_loopback, Ordering::Relaxed);
                self.track_input_loopback[i].store(t.input_loopback, Ordering::Relaxed);
            } else {
                self.track_armed[i].store(false, Ordering::Relaxed);
                self.track_input_loopback[i].store(false, Ordering::Relaxed);
            }
        }
    }

    pub fn any_track_armed(&self) -> bool {
        self.track_armed
            .iter()
            .any(|a| a.load(Ordering::Relaxed))
    }

    pub fn any_hw_track_armed(&self) -> bool {
        (0..MAX_TRACKS).any(|i| {
            self.track_armed[i].load(Ordering::Relaxed)
                && !self.track_input_loopback[i].load(Ordering::Relaxed)
        })
    }

    pub fn any_loopback_track_armed(&self) -> bool {
        (0..MAX_TRACKS).any(|i| {
            self.track_armed[i].load(Ordering::Relaxed)
                && self.track_input_loopback[i].load(Ordering::Relaxed)
        })
    }

    pub fn input_channels(&self) -> usize {
        self.input_channel_count.load(Ordering::Relaxed).max(1) as usize
    }

    #[inline]
    fn store_peak(atom: &AtomicU32, val: f32) {
        let prev = f32::from_bits(atom.load(Ordering::Relaxed));
        let decayed = (prev * 0.85).max(val);
        atom.store(decayed.to_bits(), Ordering::Relaxed);
    }

    /// Lock-free atomic peak max (safe when hardware input & loopback callbacks run concurrently).
    #[inline]
    pub(crate) fn store_peak_max(atom: &AtomicU32, val: f32) {
        let mut cur = atom.load(Ordering::Relaxed);
        while val > f32::from_bits(cur) {
            match atom.compare_exchange_weak(
                cur,
                val.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }

    pub fn take_master_peaks(&self) -> (f32, f32) {
        let l = f32::from_bits(self.master_peak_l.swap(0, Ordering::Relaxed));
        let r = f32::from_bits(self.master_peak_r.swap(0, Ordering::Relaxed));
        (l, r)
    }

    pub fn take_input_peaks(&self) -> (f32, f32) {
        if !self.any_track_armed() {
            self.input_peak_l.store(0, Ordering::Relaxed);
            self.input_peak_r.store(0, Ordering::Relaxed);
            return (0.0, 0.0);
        }
        let l = f32::from_bits(self.input_peak_l.swap(0, Ordering::Relaxed));
        let r = f32::from_bits(self.input_peak_r.swap(0, Ordering::Relaxed));
        (l, r)
    }

    pub fn get_status(&self) -> TransportStatus {
        TransportStatus::from_u32(self.status.load(Ordering::Relaxed))
    }

    pub fn get_playhead(&self) -> u64 {
        self.playhead_samples.load(Ordering::Relaxed)
    }

    /// Exact expected recorded frame count for a track at `track_sr`, derived directly from the
    /// master Playhead clock (`playhead_samples - record_start_sample`) so multi-source tracks
    /// (hardware mic + system loopback) never drift ahead of or behind the Playhead.
    pub fn expected_rec_frames(&self, track_sr: u32) -> u64 {
        let ph = self.playhead_samples.load(Ordering::Relaxed);
        let st = self.record_start_sample.load(Ordering::Relaxed);
        let proj_sr = self.project_sample_rate.load(Ordering::Relaxed).max(1) as f64;
        let elapsed_proj = ph.saturating_sub(st) as f64;
        ((elapsed_proj * track_sr.max(1) as f64) / proj_sr).round() as u64
    }
}

enum RtMode {
    Stopped,
    Normal {
        loop_range: Option<(u64, u64)>,
    },
    Range {
        start: u64,
        end: u64,
        loop_enabled: bool,
        follow_selection: bool,
    },
    OverSelection {
        pre_start: u64,
        sel_start: u64,
        sel_end: u64,
        post_end: u64,
        loop_enabled: bool,
        in_post: bool,
    },
    Scrub {
        speed: f32,
    },
    ClipPreview {
        buffer: Arc<AudioBuffer>,
        pos_f: f64,
    },
    Recording {
        armed_mask: u32,
        _mode: RecordMode,
        punch_in_marker: Option<u64>,
        punched_in: bool,
    },
}

struct RtPlaybackState {
    mode: RtMode,
    paused: bool,
    pos_f: f64,
    track_dsp: Vec<TrackChannelDsp>,
    clip_dsp: Vec<[(u64, TrackChannelDsp); 2]>,
    master_dsp: MasterBusDsp,
}

impl RtPlaybackState {
    fn reset_dsp(&mut self) {
        for d in &mut self.track_dsp {
            d.reset();
        }
        for pair in &mut self.clip_dsp {
            for (cid, d) in pair.iter_mut() {
                *cid = 0;
                d.reset();
            }
        }
        self.master_dsp.reset();
    }
}

pub struct AudioEngine {
    pub graph: Arc<ArcSwap<PlaybackGraph>>,
    pub shared: Arc<SharedAudioState>,
    cmd_tx: Mutex<Producer<TransportCommand>>,
    rec_rx: [Mutex<Consumer<(f32, f32)>>; MAX_TRACKS],
    _output_stream: Option<Stream>,
    _input_stream: Option<Stream>,
    _loopback_stream: Option<LoopbackStream>,
    preferred_input: Option<String>,
    rec_txs: RecTxArray,
    mon_tx: Arc<Mutex<Producer<(f32, f32)>>>,
    pub output_device_name: String,
    pub input_device_name: String,
    /// Per-channel hardware input names discovered from CoreAudio (e.g. "ADAT 1", "MON L", "Mic 1")
    /// or fallback "In 1", "In 2", ...
    pub input_channel_names: Vec<String>,
    pub last_error: Option<String>,
}

impl AudioEngine {
    pub fn list_output_devices() -> Vec<String> {
        let host = cpal::default_host();
        host.output_devices()
            .map(|devs| devs.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default()
    }

    pub fn list_input_devices() -> Vec<String> {
        let host = cpal::default_host();
        host.input_devices()
            .map(|devs| devs.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default()
    }

    pub fn new(
        initial_graph: PlaybackGraph,
        preferred_output: Option<&str>,
        preferred_input: Option<&str>,
    ) -> Self {
        let init_proj_sr = initial_graph.sample_rate.max(1);
        let graph = Arc::new(ArcSwap::from_pointee(initial_graph));
        let shared = Arc::new(SharedAudioState::new());
        shared
            .project_sample_rate
            .store(init_proj_sr, Ordering::Relaxed);
        let (cmd_tx, cmd_rx) = RingBuffer::<TransportCommand>::new(128);

        let mut rec_txs_v: Vec<Mutex<Producer<(f32, f32)>>> = Vec::with_capacity(MAX_TRACKS);
        let mut rec_rxs: Vec<Mutex<Consumer<(f32, f32)>>> = Vec::with_capacity(MAX_TRACKS);
        for _ in 0..MAX_TRACKS {
            let (tx, rx) = RingBuffer::<(f32, f32)>::new(48000 * 10);
            rec_txs_v.push(Mutex::new(tx));
            rec_rxs.push(Mutex::new(rx));
        }
        let rec_tx_arr: [Mutex<Producer<(f32, f32)>>; MAX_TRACKS] =
            rec_txs_v.try_into().ok().unwrap();
        let rec_rx_arr: [Mutex<Consumer<(f32, f32)>>; MAX_TRACKS] =
            rec_rxs.try_into().ok().unwrap();

        let (mon_tx, mon_rx) = RingBuffer::<(f32, f32)>::new(16384);
        let rec_txs: RecTxArray = Arc::new(rec_tx_arr);
        let mon_tx = Arc::new(Mutex::new(mon_tx));

        let mut engine = Self {
            graph,
            shared,
            cmd_tx: Mutex::new(cmd_tx),
            rec_rx: rec_rx_arr,
            _output_stream: None,
            _input_stream: None,
            _loopback_stream: None,
            preferred_input: preferred_input.map(|s| s.to_string()),
            rec_txs,
            mon_tx,
            output_device_name: "None".to_string(),
            input_device_name: "None".to_string(),
            input_channel_names: vec!["In 1".to_string(), "In 2".to_string()],
            last_error: None,
        };

        engine.init_streams(preferred_output, preferred_input, cmd_rx, mon_rx);
        engine
    }

    fn init_streams(
        &mut self,
        preferred_output: Option<&str>,
        preferred_input: Option<&str>,
        cmd_rx: Consumer<TransportCommand>,
        mon_rx: Consumer<(f32, f32)>,
    ) {
        let host = cpal::default_host();

        // Output device
        let out_dev = preferred_output
            .and_then(|name| {
                host.output_devices()
                    .ok()?
                    .find(|d| d.name().ok().as_deref() == Some(name))
            })
            .or_else(|| host.default_output_device());

        if let Some(dev) = out_dev {
            self.output_device_name = dev.name().unwrap_or_else(|_| "Default Output".to_string());
            match dev.default_output_config() {
                Ok(supported) => {
                    let sample_format = supported.sample_format();
                    let config: StreamConfig = supported.into();
                    let out_sr = config.sample_rate.0;
                    let out_ch = config.channels as usize;
                    self.shared.output_sample_rate.store(out_sr, Ordering::Relaxed);

                    let graph_c = self.graph.clone();
                    let shared_c = self.shared.clone();
                    let stream_res = build_output_stream(
                        &dev,
                        &config,
                        sample_format,
                        out_sr,
                        out_ch,
                        graph_c,
                        shared_c,
                        cmd_rx,
                        mon_rx,
                    );
                    match stream_res {
                        Ok(s) => {
                            if let Err(e) = s.play() {
                                self.last_error = Some(format!("Output play error: {}", e));
                            } else {
                                self._output_stream = Some(s);
                            }
                        }
                        Err(e) => self.last_error = Some(format!("Output stream error: {}", e)),
                    }
                }
                Err(e) => self.last_error = Some(format!("Output config error: {}", e)),
            }
        } else {
            self.last_error = Some("No audio output device found".to_string());
        }

        // Input device: probe name, sample rate & hardware channel labels at startup,
        // but DO NOT open/start the hardware capture stream until at least one track is armed!
        // (Matches broadcast hardware like Digigram + Lawo consoles where opening Capture engages pass-through.)
        let in_dev = preferred_input
            .and_then(|name| {
                host.input_devices()
                    .ok()?
                    .find(|d| d.name().ok().as_deref() == Some(name))
            })
            .or_else(|| host.default_input_device());

        if let Some(dev) = in_dev {
            self.input_device_name = dev.name().unwrap_or_else(|_| "Default Input".to_string());
            if let Ok(supported) = dev.default_input_config() {
                let config: StreamConfig = supported.into();
                let in_sr = config.sample_rate.0;
                let in_ch = (config.channels as usize).max(1);
                self.shared.input_sample_rate.store(in_sr, Ordering::Relaxed);
                self.shared
                    .input_channel_count
                    .store(in_ch as u32, Ordering::Relaxed);
                self.input_channel_names =
                    query_hardware_input_channel_names(&self.input_device_name, in_ch);
            }
        }
    }

    /// Independently manage hardware capture (`_input_stream`) and PC/System Loopback
    /// (`_loopback_stream`) strictly on-demand:
    /// - Arming ONLY a PC Loopback track opens `_loopback_stream` while keeping hardware input CLOSED!
    /// - Arming a hardware input track opens `_input_stream` while keeping loopback CLOSED!
    /// - Disarming all tracks immediately closes both streams and clears input meters.
    fn ensure_capture_streams_state(&mut self) {
        let need_hw = self.shared.any_hw_track_armed();
        let need_lb = self.shared.any_loopback_track_armed();

        // 1. Hardware Input Stream (Digigram / Audio Interface)
        if !need_hw {
            if self._input_stream.is_some() {
                self._input_stream = None;
            }
        } else if self._input_stream.is_none() {
            let host = cpal::default_host();
            let in_dev = self
                .preferred_input
                .as_deref()
                .and_then(|name| {
                    host.input_devices()
                        .ok()?
                        .find(|d| d.name().ok().as_deref() == Some(name))
                })
                .or_else(|| host.default_input_device());

            if let Some(dev) = in_dev {
                self.input_device_name = dev.name().unwrap_or_else(|_| "Default Input".to_string());
                match dev.default_input_config() {
                    Ok(supported) => {
                        let sample_format = supported.sample_format();
                        let config: StreamConfig = supported.into();
                        let in_sr = config.sample_rate.0;
                        let in_ch = (config.channels as usize).max(1);
                        self.shared.input_sample_rate.store(in_sr, Ordering::Relaxed);
                        self.shared
                            .input_channel_count
                            .store(in_ch as u32, Ordering::Relaxed);
                        self.input_channel_names =
                            query_hardware_input_channel_names(&self.input_device_name, in_ch);

                        match build_input_stream(
                            &dev,
                            &config,
                            sample_format,
                            in_ch,
                            self.shared.clone(),
                            self.rec_txs.clone(),
                            self.mon_tx.clone(),
                        ) {
                            Ok(s) => {
                                if let Err(e) = s.play() {
                                    self.last_error = Some(format!("Input play error: {}", e));
                                } else {
                                    self._input_stream = Some(s);
                                }
                            }
                            Err(e) => self.last_error = Some(format!("Input stream error: {}", e)),
                        }
                    }
                    Err(e) => self.last_error = Some(format!("Input config error: {}", e)),
                }
            }
        }

        // 2. Built-in PC / System Loopback Stream (excludes OBAE's own playback)
        if !need_lb {
            if self._loopback_stream.is_some() {
                self._loopback_stream = None;
            }
        } else if self._loopback_stream.is_none() {
            let pref_sr = self.shared.output_sample_rate.load(Ordering::Relaxed).max(44100);
            match LoopbackStream::start(pref_sr, self.shared.clone(), self.rec_txs.clone()) {
                Ok(lb) => {
                    self.shared
                        .loopback_sample_rate
                        .store(lb.sample_rate, Ordering::Relaxed);
                    self._loopback_stream = Some(lb);
                }
                Err(e) => {
                    self.last_error = Some(format!("PC Loopback: {}", e));
                }
            }
        }

        if !need_hw && !need_lb {
            self.shared.input_peak_l.store(0, Ordering::Relaxed);
            self.shared.input_peak_r.store(0, Ordering::Relaxed);
        }
    }

    pub fn update_graph(&mut self, project: &Project) {
        self.shared
            .project_sample_rate
            .store(project.sample_rate.max(1), Ordering::Relaxed);
        self.graph.store(Arc::new(PlaybackGraph::from_project(project)));
        self.shared.sync_track_routing(project);
        self.ensure_capture_streams_state();
    }

    pub fn sync_routing(&mut self, project: &Project) {
        self.shared.sync_track_routing(project);
        self.ensure_capture_streams_state();
    }

    pub fn send(&self, cmd: TransportCommand) {
        let _ = self.cmd_tx.lock().push(cmd);
    }

    /// Drain newly recorded `(L, R)` samples for a specific track `0..MAX_TRACKS`.
    pub fn drain_recorded_track(
        &self,
        track_idx: usize,
        out_l: &mut Vec<f32>,
        out_r: &mut Vec<f32>,
    ) -> usize {
        if track_idx >= MAX_TRACKS {
            return 0;
        }
        let mut rx = self.rec_rx[track_idx].lock();
        let mut count = 0;
        while let Ok((l, r)) = rx.pop() {
            out_l.push(l);
            out_r.push(r);
            count += 1;
        }
        count
    }

    pub fn clear_all_recorded_buffers(&self) {
        for rx_m in &self.rec_rx {
            let mut rx = rx_m.lock();
            while rx.pop().is_ok() {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_output_stream(
    dev: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    out_sr: u32,
    out_ch: usize,
    graph: Arc<ArcSwap<PlaybackGraph>>,
    shared: Arc<SharedAudioState>,
    mut cmd_rx: Consumer<TransportCommand>,
    mut mon_rx: Consumer<(f32, f32)>,
) -> Result<Stream, String> {
    let mut rt = RtPlaybackState {
        mode: RtMode::Stopped,
        paused: false,
        pos_f: 0.0,
        track_dsp: (0..MAX_TRACKS).map(|_| TrackChannelDsp::new(out_sr)).collect(),
        clip_dsp: (0..MAX_TRACKS)
            .map(|_| [(0, TrackChannelDsp::new(out_sr)), (0, TrackChannelDsp::new(out_sr))])
            .collect(),
        master_dsp: MasterBusDsp::new(out_sr),
    };

    let err_fn = |err| eprintln!("Audio output error: {}", err);
    let shared_peaks = shared.clone();

    let mut render_frame = move || -> (f32, f32) {
        // Process any queued transport commands (lock-free)
        while let Ok(cmd) = cmd_rx.pop() {
            // Broadcast safety lock: while recording (or pre-roll), ONLY Stop can end recording!
            // Ignore all playback, audition (1-6), scrub, pause, clip preview, and seek commands.
            if matches!(rt.mode, RtMode::Recording { .. }) && !matches!(cmd, TransportCommand::Stop) {
                continue;
            }
            match cmd {
                TransportCommand::Stop => {
                    rt.mode = RtMode::Stopped;
                    rt.paused = false;
                    rt.reset_dsp();
                    for gr in &shared.track_gr_db {
                        gr.store(0, Ordering::Relaxed);
                    }
                    for gr in &shared.track_slm_gr_db {
                        gr.store(0, Ordering::Relaxed);
                    }
                    for gr in &shared.track_lim_gr_db {
                        gr.store(0, Ordering::Relaxed);
                    }
                    shared.recording_active.store(false, Ordering::Relaxed);
                    shared
                        .status
                        .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                }
                TransportCommand::PauseToggle => match rt.mode {
                    RtMode::Stopped => {}
                    _ => {
                        rt.paused = !rt.paused;
                        if rt.paused {
                            shared.recording_active.store(false, Ordering::Relaxed);
                            shared
                                .status
                                .store(TransportStatus::Paused.to_u32(), Ordering::Relaxed);
                        } else {
                            let st = match rt.mode {
                                RtMode::Recording {
                                    punched_in: true, ..
                                } => {
                                    shared.recording_active.store(true, Ordering::Relaxed);
                                    TransportStatus::Recording
                                }
                                RtMode::Recording {
                                    punched_in: false, ..
                                } => TransportStatus::RecordingPreRoll,
                                RtMode::ClipPreview { .. } => TransportStatus::ClipPreview,
                                _ => TransportStatus::Playing,
                            };
                            shared.status.store(st.to_u32(), Ordering::Relaxed);
                        }
                    }
                },
                TransportCommand::PlayNormal { from, loop_range } => {
                    rt.pos_f = from as f64;
                    rt.paused = false;
                    rt.mode = RtMode::Normal { loop_range };
                    shared.recording_active.store(false, Ordering::Relaxed);
                    shared.playhead_samples.store(from, Ordering::Relaxed);
                    shared
                        .status
                        .store(TransportStatus::Playing.to_u32(), Ordering::Relaxed);
                }
                TransportCommand::PlaySelection {
                    start,
                    end,
                    loop_enabled,
                } => {
                    rt.pos_f = start as f64;
                    rt.paused = false;
                    rt.mode = RtMode::Range {
                        start,
                        end,
                        loop_enabled,
                        follow_selection: true,
                    };
                    shared.recording_active.store(false, Ordering::Relaxed);
                    shared.playhead_samples.store(start, Ordering::Relaxed);
                    shared
                        .status
                        .store(TransportStatus::Playing.to_u32(), Ordering::Relaxed);
                }
                TransportCommand::PlayRange {
                    start,
                    end,
                    loop_enabled,
                } => {
                    rt.pos_f = start as f64;
                    rt.paused = false;
                    rt.mode = RtMode::Range {
                        start,
                        end,
                        loop_enabled,
                        follow_selection: false,
                    };
                    shared.recording_active.store(false, Ordering::Relaxed);
                    shared.playhead_samples.store(start, Ordering::Relaxed);
                    shared
                        .status
                        .store(TransportStatus::Playing.to_u32(), Ordering::Relaxed);
                }
                TransportCommand::PlayOverSelection {
                    pre_start,
                    sel_start,
                    sel_end,
                    post_end,
                    loop_enabled,
                } => {
                    rt.pos_f = pre_start as f64;
                    rt.paused = false;
                    rt.mode = RtMode::OverSelection {
                        pre_start,
                        sel_start,
                        sel_end,
                        post_end,
                        loop_enabled,
                        in_post: false,
                    };
                    shared.recording_active.store(false, Ordering::Relaxed);
                    shared.playhead_samples.store(pre_start, Ordering::Relaxed);
                    shared
                        .status
                        .store(TransportStatus::Playing.to_u32(), Ordering::Relaxed);
                }
                TransportCommand::PlayScrub { from, speed } => {
                    rt.pos_f = from as f64;
                    rt.paused = false;
                    rt.mode = RtMode::Scrub { speed };
                    shared.recording_active.store(false, Ordering::Relaxed);
                    shared
                        .status
                        .store(TransportStatus::Playing.to_u32(), Ordering::Relaxed);
                }
                TransportCommand::PlayClipPreview { buffer } => {
                    rt.paused = false;
                    rt.mode = RtMode::ClipPreview { buffer, pos_f: 0.0 };
                    shared.recording_active.store(false, Ordering::Relaxed);
                    shared
                        .status
                        .store(TransportStatus::ClipPreview.to_u32(), Ordering::Relaxed);
                }
                TransportCommand::StartRecord {
                    from,
                    armed_mask,
                    mode,
                    punch_in_marker,
                } => {
                    rt.pos_f = from as f64;
                    rt.paused = false;
                    let immediate = punch_in_marker.map(|m| m <= from).unwrap_or(true);
                    rt.mode = RtMode::Recording {
                        armed_mask,
                        _mode: mode,
                        punch_in_marker,
                        punched_in: immediate,
                    };
                    shared.playhead_samples.store(from, Ordering::Relaxed);
                    if immediate {
                        shared.record_start_sample.store(from, Ordering::Relaxed);
                        shared.recording_active.store(true, Ordering::Relaxed);
                        shared
                            .status
                            .store(TransportStatus::Recording.to_u32(), Ordering::Relaxed);
                    } else {
                        shared.recording_active.store(false, Ordering::Relaxed);
                        shared.status.store(
                            TransportStatus::RecordingPreRoll.to_u32(),
                            Ordering::Relaxed,
                        );
                    }
                }
                TransportCommand::Seek(pos) => {
                    // Never teleport the live recording playhead while actively recording!
                    if !matches!(rt.mode, RtMode::Recording { .. }) {
                        rt.pos_f = pos as f64;
                        rt.reset_dsp();
                        shared.playhead_samples.store(pos, Ordering::Relaxed);
                    }
                }
            }
        }

        // Drain optional software input monitoring ringbuffer (only when armed)
        let mon_sample = if shared.input_monitor_enabled.load(Ordering::Relaxed)
            && shared.any_track_armed()
        {
            mon_rx.pop().unwrap_or((0.0, 0.0))
        } else {
            while mon_rx.pop().is_ok() {}
            (0.0, 0.0)
        };

        if rt.paused {
            return mon_sample;
        }

        let g = graph.load();
        let step = g.sample_rate as f64 / out_sr.max(1) as f64;

        let (mut l, mut r) = match &mut rt.mode {
            RtMode::Stopped => (0.0, 0.0),
            RtMode::Normal { loop_range } => {
                let sample = g.sample_mix_with_dsp(rt.pos_f, 0, &mut rt.track_dsp, &mut rt.clip_dsp);
                rt.pos_f += step;
                let live_lp = shared.live_loop_enabled.load(Ordering::Relaxed);
                let live_s = shared.live_sel_start.load(Ordering::Relaxed);
                let live_e = shared.live_sel_end.load(Ordering::Relaxed);
                let active_loop = if live_lp && live_e > live_s {
                    Some((live_s, live_e))
                } else if live_lp {
                    *loop_range
                } else {
                    None
                };
                if let Some((ls, le)) = active_loop {
                    if le > ls && (rt.pos_f >= le as f64 || rt.pos_f < ls as f64) {
                        rt.pos_f = ls as f64;
                    }
                } else if g.content_end > 0 && rt.pos_f >= g.content_end as f64 {
                    rt.pos_f = g.content_end as f64;
                    rt.mode = RtMode::Stopped;
                    shared
                        .status
                        .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                }
                shared
                    .playhead_samples
                    .store(rt.pos_f.max(0.0) as u64, Ordering::Relaxed);
                sample
            }
            RtMode::Range {
                start,
                end,
                loop_enabled,
                follow_selection,
            } => {
                let (s, e, lp) = if *follow_selection {
                    let live_s = shared.live_sel_start.load(Ordering::Relaxed);
                    let live_e = shared.live_sel_end.load(Ordering::Relaxed);
                    let live_lp = shared.live_loop_enabled.load(Ordering::Relaxed);
                    if live_e > live_s {
                        *start = live_s;
                        *end = live_e;
                    }
                    (*start, *end, live_lp)
                } else {
                    (*start, *end, *loop_enabled)
                };
                if e <= s {
                    rt.mode = RtMode::Stopped;
                    shared
                        .status
                        .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                    (0.0, 0.0)
                } else {
                    if lp && rt.pos_f < s as f64 {
                        rt.pos_f = s as f64;
                    }
                    let sample = g.sample_mix_with_dsp(rt.pos_f, 0, &mut rt.track_dsp, &mut rt.clip_dsp);
                    rt.pos_f += step;
                    if rt.pos_f >= e as f64 {
                        if lp {
                            rt.pos_f = s as f64;
                        } else {
                            rt.pos_f = e as f64;
                            rt.mode = RtMode::Stopped;
                            shared
                                .status
                                .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                        }
                    }
                    shared
                        .playhead_samples
                        .store(rt.pos_f.max(0.0) as u64, Ordering::Relaxed);
                    sample
                }
            }
            RtMode::OverSelection {
                pre_start,
                sel_start,
                sel_end,
                post_end,
                loop_enabled,
                in_post,
            } => {
                let ps = *pre_start;
                let ss = *sel_start;
                let se = *sel_end;
                let pe = *post_end;
                let lp = *loop_enabled;
                let xf = g.micro_crossfade_samples.max(16) as f64;

                let sample = if !*in_post {
                    let rem = ss as f64 - rt.pos_f;
                    if rem <= xf && rem > 0.0 {
                        let t = (1.0 - (rem / xf)).clamp(0.0, 1.0) as f32;
                        let (l1, r1) = g.sample_mix_with_dsp(rt.pos_f, 0, &mut rt.track_dsp, &mut rt.clip_dsp);
                        let post_pos = se as f64 + (xf - rem);
                        let (l2, r2) = g.sample_mix_interp_raw(post_pos, 0);
                        (l1 * (1.0 - t) + l2 * t, r1 * (1.0 - t) + r2 * t)
                    } else {
                        g.sample_mix_with_dsp(rt.pos_f, 0, &mut rt.track_dsp, &mut rt.clip_dsp)
                    }
                } else {
                    g.sample_mix_with_dsp(rt.pos_f, 0, &mut rt.track_dsp, &mut rt.clip_dsp)
                };

                rt.pos_f += step;
                if !*in_post && rt.pos_f >= ss as f64 {
                    *in_post = true;
                    rt.pos_f = se as f64 + xf.min((pe.saturating_sub(se)) as f64);
                } else if *in_post && rt.pos_f >= pe as f64 {
                    if lp {
                        *in_post = false;
                        rt.pos_f = ps as f64;
                    } else {
                        rt.pos_f = pe as f64;
                        rt.mode = RtMode::Stopped;
                        shared
                            .status
                            .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                    }
                }
                shared
                    .playhead_samples
                    .store(rt.pos_f.max(0.0) as u64, Ordering::Relaxed);
                sample
            }
            RtMode::Scrub { speed } => {
                let sp = *speed;
                let live_lp = shared.live_loop_enabled.load(Ordering::Relaxed);
                let live_s = shared.live_sel_start.load(Ordering::Relaxed);
                let live_e = shared.live_sel_end.load(Ordering::Relaxed);
                let active_loop = if live_lp && live_e > live_s {
                    Some((live_s as f64, live_e as f64))
                } else if live_lp && g.content_end > 0 {
                    Some((0.0, g.content_end as f64))
                } else {
                    None
                };

                // Clamp starting position into loop bounds when Loop is enabled
                if let Some((ls, le)) = active_loop {
                    if sp >= 0.0 && (rt.pos_f < ls || rt.pos_f >= le) {
                        rt.pos_f = ls;
                    } else if sp < 0.0 && (rt.pos_f <= ls || rt.pos_f > le) {
                        rt.pos_f = (le - 1.0).max(ls);
                    }
                }

                let sample = g.sample_mix_interp_raw(rt.pos_f, 0);
                rt.pos_f += step * (sp as f64);

                if let Some((ls, le)) = active_loop {
                    if sp >= 0.0 && rt.pos_f >= le {
                        rt.pos_f = ls;
                    } else if sp < 0.0 && rt.pos_f < ls {
                        rt.pos_f = (le - 1.0).max(ls);
                    }
                } else if rt.pos_f < 0.0 {
                    rt.pos_f = 0.0;
                    rt.mode = RtMode::Stopped;
                    shared
                        .status
                        .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                } else if g.content_end > 0 && rt.pos_f > g.content_end as f64 {
                    rt.pos_f = g.content_end as f64;
                    rt.mode = RtMode::Stopped;
                    shared
                        .status
                        .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                }
                shared
                    .playhead_samples
                    .store(rt.pos_f.max(0.0) as u64, Ordering::Relaxed);
                sample
            }
            RtMode::ClipPreview { buffer, pos_f } => {
                let buf_step = buffer.sample_rate as f64 / out_sr.max(1) as f64;
                let idx = *pos_f as usize;
                let sample = if idx < buffer.left.len() {
                    buffer.sample_lr(idx)
                } else {
                    (0.0, 0.0)
                };
                *pos_f += buf_step;
                if *pos_f >= buffer.left.len() as f64 {
                    rt.mode = RtMode::Stopped;
                    shared
                        .status
                        .store(TransportStatus::Stopped.to_u32(), Ordering::Relaxed);
                }
                sample
            }
            RtMode::Recording {
                armed_mask,
                punch_in_marker,
                punched_in,
                ..
            } => {
                if !*punched_in {
                    if let Some(m) = *punch_in_marker {
                        if rt.pos_f >= m as f64 {
                            *punched_in = true;
                            shared.record_start_sample.store(m, Ordering::Relaxed);
                            shared.recording_active.store(true, Ordering::Relaxed);
                            shared
                                .status
                                .store(TransportStatus::Recording.to_u32(), Ordering::Relaxed);
                        }
                    }
                }
                let muted_mask = if *punched_in { *armed_mask } else { 0 };
                let sample = g.sample_mix_with_dsp(rt.pos_f, muted_mask, &mut rt.track_dsp, &mut rt.clip_dsp);
                rt.pos_f += step;
                shared
                    .playhead_samples
                    .store(rt.pos_f.max(0.0) as u64, Ordering::Relaxed);
                sample
            }
        };

        // Process Stereo Out (Master Bus: Volume -> 3-Band EQ -> 1:2.4 Comp -> Brickwall Limiter)
        if !matches!(rt.mode, RtMode::Stopped | RtMode::ClipPreview { .. }) {
            let (ml, mr) = rt.master_dsp.process_sample(l, r, g.master);
            l = ml;
            r = mr;
            shared
                .master_comp_gr_db
                .store(rt.master_dsp.last_comp_gr_db.to_bits(), Ordering::Relaxed);
            shared
                .master_lim_gr_db
                .store(rt.master_dsp.last_lim_gr_db.to_bits(), Ordering::Relaxed);
        } else {
            shared.master_comp_gr_db.store(0.0_f32.to_bits(), Ordering::Relaxed);
            shared.master_lim_gr_db.store(0.0_f32.to_bits(), Ordering::Relaxed);
        }

        // Publish live per-track compressor Gain Reduction (dB)
        for i in 0..MAX_TRACKS {
            shared.track_gr_db[i].store(rt.track_dsp[i].last_gr_db.to_bits(), Ordering::Relaxed);
            shared.track_slm_gr_db[i]
                .store(rt.track_dsp[i].last_slm_gr_db.to_bits(), Ordering::Relaxed);
            shared.track_lim_gr_db[i]
                .store(rt.track_dsp[i].last_lim_gr_db.to_bits(), Ordering::Relaxed);
        }

        l += mon_sample.0;
        r += mon_sample.1;
        (l, r)
    };

    match format {
        SampleFormat::F32 => dev
            .build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    let mut pk_l = 0.0_f32;
                    let mut pk_r = 0.0_f32;
                    for frame in data.chunks_mut(out_ch) {
                        let (l, r) = render_frame();
                        pk_l = pk_l.max(l.abs());
                        pk_r = pk_r.max(r.abs());
                        let cl = l.clamp(-1.0, 1.0);
                        let cr = r.clamp(-1.0, 1.0);
                        if out_ch == 1 {
                            frame[0] = 0.5 * (cl + cr);
                        } else {
                            frame[0] = cl;
                            frame[1] = cr;
                            for extra in &mut frame[2..] {
                                *extra = 0.0;
                            }
                        }
                    }
                    SharedAudioState::store_peak(&shared_peaks.master_peak_l, pk_l);
                    SharedAudioState::store_peak(&shared_peaks.master_peak_r, pk_r);
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        SampleFormat::I16 => dev
            .build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    let mut pk_l = 0.0_f32;
                    let mut pk_r = 0.0_f32;
                    for frame in data.chunks_mut(out_ch) {
                        let (l, r) = render_frame();
                        pk_l = pk_l.max(l.abs());
                        pk_r = pk_r.max(r.abs());
                        let cl = l.clamp(-1.0, 1.0);
                        let cr = r.clamp(-1.0, 1.0);
                        if out_ch == 1 {
                            frame[0] = (0.5 * (cl + cr) * 32767.0) as i16;
                        } else {
                            frame[0] = (cl * 32767.0) as i16;
                            frame[1] = (cr * 32767.0) as i16;
                            for extra in &mut frame[2..] {
                                *extra = 0;
                            }
                        }
                    }
                    SharedAudioState::store_peak(&shared_peaks.master_peak_l, pk_l);
                    SharedAudioState::store_peak(&shared_peaks.master_peak_r, pk_r);
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        SampleFormat::U16 => dev
            .build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    let mut pk_l = 0.0_f32;
                    let mut pk_r = 0.0_f32;
                    for frame in data.chunks_mut(out_ch) {
                        let (l, r) = render_frame();
                        pk_l = pk_l.max(l.abs());
                        pk_r = pk_r.max(r.abs());
                        let to_u16 = |s: f32| ((s * 0.5 + 0.5).clamp(0.0, 1.0) * 65535.0) as u16;
                        if out_ch == 1 {
                            frame[0] = to_u16(0.5 * (l + r));
                        } else {
                            frame[0] = to_u16(l);
                            frame[1] = to_u16(r);
                            for extra in &mut frame[2..] {
                                *extra = 32768;
                            }
                        }
                    }
                    SharedAudioState::store_peak(&shared_peaks.master_peak_l, pk_l);
                    SharedAudioState::store_peak(&shared_peaks.master_peak_r, pk_r);
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        other => Err(format!("Unsupported output sample format: {:?}", other)),
    }
}

/// Real-time multi-channel hardware input capture:
/// - Reads per-track arm, channel index, and mono/stereo flags lock-free.
/// - Input meter stays strictly silent (0.0) unless at least one track is armed!
/// - Supports simultaneous recording on 1..4 armed tracks from any hardware channels on the interface.
fn build_input_stream(
    dev: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    in_ch: usize,
    shared: Arc<SharedAudioState>,
    rec_txs: RecTxArray,
    mon_tx: Arc<Mutex<Producer<(f32, f32)>>>,
) -> Result<Stream, String> {
    let err_fn = |err| eprintln!("Audio input error: {}", err);
    let shared_pk = shared.clone();

    let process_block = move |get_ch: &dyn Fn(usize, usize) -> f32, frames: usize| {
        let mut armed = [false; MAX_TRACKS];
        let mut ch_idx = [0_usize; MAX_TRACKS];
        let mut stereo = [false; MAX_TRACKS];
        let mut any_hw_armed = false;

        for t in 0..MAX_TRACKS {
            let a = shared.track_armed[t].load(Ordering::Relaxed)
                && !shared.track_input_loopback[t].load(Ordering::Relaxed);
            armed[t] = a;
            if a {
                any_hw_armed = true;
                ch_idx[t] = (shared.track_input_channel[t].load(Ordering::Relaxed) as usize)
                    .min(in_ch.saturating_sub(1));
                stereo[t] = shared.track_input_stereo[t].load(Ordering::Relaxed);
            }
        }

        if !any_hw_armed {
            return;
        }

        let rec_on = shared.recording_active.load(Ordering::Relaxed);
        let mon_on = shared.input_monitor_enabled.load(Ordering::Relaxed);
        let mut mon_guard = if mon_on { mon_tx.try_lock() } else { None };
        let mut pk_l = 0.0_f32;
        let mut pk_r = 0.0_f32;

        // Lock only armed hardware tracks' producers once per block
        let mut rec_guards: [Option<parking_lot::MutexGuard<'_, Producer<(f32, f32)>>>; MAX_TRACKS] =
            std::array::from_fn(|t| {
                if rec_on && armed[t] {
                    rec_txs[t].try_lock()
                } else {
                    None
                }
            });

        for f in 0..frames {
            let mut mon_l = 0.0_f32;
            let mut mon_r = 0.0_f32;

            for t in 0..MAX_TRACKS {
                if !armed[t] {
                    continue;
                }
                let c0 = ch_idx[t];
                let (l, r) = if stereo[t] {
                    let c1 = (c0 + 1).min(in_ch.saturating_sub(1));
                    (get_ch(f, c0), get_ch(f, c1))
                } else {
                    let s = get_ch(f, c0);
                    (s, s)
                };

                pk_l = pk_l.max(l.abs());
                pk_r = pk_r.max(r.abs());

                if let Some(ref mut tx) = rec_guards[t] {
                    let _ = tx.push((l, r));
                }
                if mon_on {
                    mon_l += l;
                    mon_r += r;
                }
            }

            if let Some(ref mut mg) = mon_guard {
                let _ = mg.push((mon_l.clamp(-1.0, 1.0), mon_r.clamp(-1.0, 1.0)));
            }
        }

        SharedAudioState::store_peak_max(&shared_pk.input_peak_l, pk_l);
        SharedAudioState::store_peak_max(&shared_pk.input_peak_r, pk_r);
    };

    let ch = in_ch.max(1);
    match format {
        SampleFormat::F32 => dev
            .build_input_stream(
                config,
                move |data: &[f32], _| {
                    let frames = data.len() / ch;
                    process_block(&|f, c| data[f * ch + c], frames);
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        SampleFormat::I16 => dev
            .build_input_stream(
                config,
                move |data: &[i16], _| {
                    let frames = data.len() / ch;
                    process_block(&|f, c| data[f * ch + c] as f32 / 32768.0, frames);
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        SampleFormat::U16 => dev
            .build_input_stream(
                config,
                move |data: &[u16], _| {
                    let frames = data.len() / ch;
                    process_block(&|f, c| (data[f * ch + c] as f32 / 32768.0) - 1.0, frames);
                },
                err_fn,
                None,
            )
            .map_err(|e| e.to_string()),
        other => Err(format!("Unsupported input sample format: {:?}", other)),
    }
}

/// Format a friendly mono input label (e.g. "1: ADAT 1" or "In 1") for the Track Header dropdown.
pub fn format_input_mono_label(names: &[String], ch: usize, include_mono_suffix: bool) -> String {
    let num = ch + 1;
    let raw = names
        .get(ch)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    match raw {
        Some(n) if !n.eq_ignore_ascii_case(&format!("In {}", num)) => {
            if include_mono_suffix {
                format!("{}: {} (Mono)", num, n)
            } else {
                format!("{}: {}", num, n)
            }
        }
        _ => {
            if include_mono_suffix {
                format!("In {} (Mono)", num)
            } else {
                format!("In {}", num)
            }
        }
    }
}

/// Format a friendly stereo input pair label (e.g. "9-10: ADAT 1-2", "1-2: MON L/R", or "In 1-2").
pub fn format_input_stereo_label(
    names: &[String],
    ch_l: usize,
    include_stereo_suffix: bool,
) -> String {
    let n1 = ch_l + 1;
    let n2 = ch_l + 2;
    let raw_l = names.get(ch_l).map(|s| s.trim()).unwrap_or("");
    let raw_r = names.get(ch_l + 1).map(|s| s.trim()).unwrap_or("");

    let is_def_l = raw_l.is_empty() || raw_l.eq_ignore_ascii_case(&format!("In {}", n1));
    let is_def_r = raw_r.is_empty() || raw_r.eq_ignore_ascii_case(&format!("In {}", n2));
    if is_def_l && is_def_r {
        return if include_stereo_suffix {
            format!("In {}-{} (Stereo)", n1, n2)
        } else {
            format!("In {}-{}", n1, n2)
        };
    }

    // Smart Logic-Pro-style collapsing:
    //  "MON L" + "MON R" -> "MON L/R"
    //  "ADAT 1" + "ADAT 2" -> "ADAT 1-2"
    let combined = if let (Some(p1), Some(p2)) = (
        raw_l.strip_suffix(" L").or_else(|| raw_l.strip_suffix("_L")),
        raw_r.strip_suffix(" R").or_else(|| raw_r.strip_suffix("_R")),
    ) {
        if p1 == p2 && !p1.is_empty() {
            format!("{} L/R", p1)
        } else {
            format!("{} / {}", raw_l, raw_r)
        }
    } else {
        // Check shared prefix + trailing digits (e.g. "ADAT 1" + "ADAT 2")
        fn split_num(s: &str) -> (&str, &str) {
            let cut = s
                .rfind(|c: char| !c.is_ascii_digit())
                .map(|i| i + 1)
                .unwrap_or(0);
            (&s[..cut], &s[cut..])
        }
        let (pref1, d1) = split_num(raw_l);
        let (pref2, d2) = split_num(raw_r);
        if !pref1.is_empty() && pref1 == pref2 && !d1.is_empty() && !d2.is_empty() {
            format!("{}{}-{}", pref1, d1, d2)
        } else if !raw_l.is_empty() && !raw_r.is_empty() {
            format!("{} / {}", raw_l, raw_r)
        } else if !raw_l.is_empty() {
            raw_l.to_string()
        } else {
            raw_r.to_string()
        }
    };

    if include_stereo_suffix {
        format!("{}-{}: {}", n1, n2, combined)
    } else {
        format!("{}-{}: {}", n1, n2, combined)
    }
}

#[cfg(target_os = "macos")]
fn query_hardware_input_channel_names(device_name: &str, channel_count: usize) -> Vec<String> {
    use std::ffi::{c_char, c_void, CStr};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    type AudioObjectID = u32;
    type OSStatus = i32;
    type CFStringRef = *const c_void;

    const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;
    const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = u32::from_be_bytes(*b"dev#");
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = u32::from_be_bytes(*b"glob");
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT: u32 = u32::from_be_bytes(*b"inpt");
    const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
    const K_AUDIO_DEVICE_PROPERTY_DEVICE_NAME_CFSTRING: u32 = u32::from_be_bytes(*b"lnam");
    const K_AUDIO_OBJECT_PROPERTY_ELEMENT_NAME: u32 = u32::from_be_bytes(*b"lchn");
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyDataSize(
            object_id: AudioObjectID,
            address: *const AudioObjectPropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            out_data_size: *mut u32,
        ) -> OSStatus;

        fn AudioObjectGetPropertyData(
            object_id: AudioObjectID,
            address: *const AudioObjectPropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> OSStatus;

        fn AudioObjectHasProperty(
            object_id: AudioObjectID,
            address: *const AudioObjectPropertyAddress,
        ) -> u8;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(cf: *const c_void);
    }

    unsafe fn cfstring_to_rust(cf: CFStringRef) -> Option<String> {
        if cf.is_null() {
            return None;
        }
        let mut buf = [0_i8; 256];
        let ok = CFStringGetCString(
            cf,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
        );
        CFRelease(cf);
        if ok != 0 {
            let s = CStr::from_ptr(buf.as_ptr() as *const c_char)
                .to_string_lossy()
                .trim()
                .to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        None
    }

    let mut fallback: Vec<String> = (1..=channel_count.max(1))
        .map(|i| format!("In {}", i))
        .collect();

    unsafe {
        let addr_devs = AudioObjectPropertyAddress {
            selector: K_AUDIO_HARDWARE_PROPERTY_DEVICES,
            scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut data_size: u32 = 0;
        if AudioObjectGetPropertyDataSize(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &addr_devs,
            0,
            std::ptr::null(),
            &mut data_size,
        ) != 0
            || data_size == 0
        {
            return fallback;
        }
        let count = (data_size as usize) / std::mem::size_of::<AudioObjectID>();
        let mut devices = vec![0 as AudioObjectID; count];
        if AudioObjectGetPropertyData(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &addr_devs,
            0,
            std::ptr::null(),
            &mut data_size,
            devices.as_mut_ptr() as *mut c_void,
        ) != 0
        {
            return fallback;
        }

        // Find the CoreAudio AudioDeviceID matching cpal's active input_device_name
        let mut matched_id: Option<AudioObjectID> = None;
        for dev_id in devices {
            let addr_name = AudioObjectPropertyAddress {
                selector: K_AUDIO_DEVICE_PROPERTY_DEVICE_NAME_CFSTRING,
                scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
                element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            };
            let mut cf_name: CFStringRef = std::ptr::null();
            let mut sz = std::mem::size_of::<CFStringRef>() as u32;
            if AudioObjectGetPropertyData(
                dev_id,
                &addr_name,
                0,
                std::ptr::null(),
                &mut sz,
                &mut cf_name as *mut CFStringRef as *mut c_void,
            ) == 0
            {
                if let Some(name) = cfstring_to_rust(cf_name) {
                    if name == device_name {
                        matched_id = Some(dev_id);
                        break;
                    }
                }
            }
        }

        let Some(dev_id) = matched_id else {
            return fallback;
        };

        // Query CoreAudio per-channel input name (`kAudioObjectPropertyElementName` = 'lchn', CFStringRef)
        // NOTE: Never query deprecated `'chnm'` as CFStringRef — it returns a raw C-string whose odd byte
        // (`'1'` = 0x31) gets misinterpreted by CoreFoundation as an ObjC tagged pointer string!
        for ch_idx in 0..channel_count.max(1) {
            let elem = (ch_idx + 1) as u32;
            let mut found_name: Option<String> = None;

            let addr_ch = AudioObjectPropertyAddress {
                selector: K_AUDIO_OBJECT_PROPERTY_ELEMENT_NAME,
                scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
                element: elem,
            };
            if AudioObjectHasProperty(dev_id, &addr_ch) != 0 {
                let mut cf_ch: CFStringRef = std::ptr::null();
                let mut sz = std::mem::size_of::<CFStringRef>() as u32;
                if AudioObjectGetPropertyData(
                    dev_id,
                    &addr_ch,
                    0,
                    std::ptr::null(),
                    &mut sz,
                    &mut cf_ch as *mut CFStringRef as *mut c_void,
                ) == 0
                {
                    if let Some(s) = cfstring_to_rust(cf_ch) {
                        // Ignore bare numeric strings like "1" so MacBook Air Mic displays clean "In 1"
                        if !s.chars().all(|c| c.is_ascii_digit()) {
                            found_name = Some(s);
                        }
                    }
                }
            }

            if let Some(name) = found_name {
                fallback[ch_idx] = name;
            }
        }
    }

    fallback
}

#[cfg(not(target_os = "macos"))]
fn query_hardware_input_channel_names(_device_name: &str, channel_count: usize) -> Vec<String> {
    (1..=channel_count.max(1))
        .map(|i| format!("In {}", i))
        .collect()
}
