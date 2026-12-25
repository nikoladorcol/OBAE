pub mod channel_strip;
pub mod clip_list;
pub mod clocks;
pub mod drag_out;
pub mod help;
pub mod shortcuts;
pub mod timeline;

/// Platform-native, guaranteed-font-safe shortcut labels (ZERO missing-glyph boxes on Windows/macOS/Linux!).
#[cfg(target_os = "macos")]
pub(crate) const MOD_PRIMARY: &str = "Cmd+";
#[cfg(not(target_os = "macos"))]
pub(crate) const MOD_PRIMARY: &str = "Ctrl+";

#[cfg(target_os = "macos")]
pub(crate) const MOD_ALT: &str = "Opt+";
#[cfg(not(target_os = "macos"))]
pub(crate) const MOD_ALT: &str = "Alt+";

#[cfg(target_os = "macos")]
pub(crate) const KEY_ENTER: &str = "Return";
#[cfg(not(target_os = "macos"))]
pub(crate) const KEY_ENTER: &str = "Enter";

#[cfg(target_os = "macos")]
pub(crate) const KEY_DEL: &str = "Delete";
#[cfg(not(target_os = "macos"))]
pub(crate) const KEY_DEL: &str = "Del";

use crate::audio::{AudioEngine, PlaybackGraph, TransportCommand, TransportStatus};
use crate::media::{self, ExportChannels, ExportFormat, ExportOptions, WavBitDepth};
use crate::model::project::{MonoSource, Project};
use crate::model::{
    format_timecode_full, parse_timecode, AudioBuffer, RecordMode, MAX_TRACKS,
};
use crate::ui::channel_strip::{
    draw_clip_fx_window, draw_comp_window, draw_delay_window, draw_eq_window,
    draw_master_comp_window, draw_master_eq_window, draw_master_limiter_window, draw_reverb_window,
    draw_slm_window, draw_track_limiter_window,
};
use crate::ui::clip_list::{draw_clip_list_panel, ClipListAction, ClipListUiState};
use crate::ui::clocks::{
    draw_qep_clocks, draw_vertical_meter_panel, BroadcastMeterBallistics, MeterMode, RecArmState,
};
use crate::ui::help::{draw_shortcuts_window, draw_user_guide_window};
use crate::ui::shortcuts::{collect_shortcuts, QepShortcut};
use crate::ui::timeline::{draw_timeline, LiveRecPreview, TimelineAction, TimelineState};
use egui::{Color32, FontId, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Instant;

enum BgJobResult {
    AddClipListItem {
        buffer: Arc<AudioBuffer>,
        name: String,
        status_msg: String,
    },
    OpenExportDialog {
        buffer: Arc<AudioBuffer>,
        default_name: String,
    },
    ExportDone {
        status_msg: String,
    },
}

#[derive(Clone)]
enum ExportTarget {
    Single(Arc<AudioBuffer>, String),
    Bulk(Vec<(Arc<AudioBuffer>, String)>),
}

struct BgJob {
    label: String,
    progress: Arc<AtomicU32>,
    rx: mpsc::Receiver<BgJobResult>,
}

struct ActiveTrackRec {
    track_idx: usize,
    is_stereo: bool,
    is_loopback: bool,
    input_sr: u32,
    raw_l: Vec<f32>,
    raw_r: Vec<f32>,
    /// Number of samples already spooled to `recovery/live_takes/` for mid-recording crash rescue.
    flushed_samples: usize,
}

struct ActiveRecording {
    mode: RecordMode,
    tracks: Vec<ActiveTrackRec>,
    punched_in: bool,
    start_sample: u64,
    last_flush: Instant,
}

/// Summary of crash-recovery artifacts detected at startup after an unclean exit / crash.
#[derive(Clone, Debug)]
struct PendingRecoveryInfo {
    project_name: String,
    audio_clip_count: usize,
    live_take_count: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct LiveTakeMeta {
    track_idx: usize,
    start_sample: u64,
    input_sr: u32,
    is_stereo: bool,
    is_loopback: bool,
    mode: RecordMode,
}

pub struct ObaeApp {
    pub project: Project,
    pub engine: AudioEngine,
    pub timeline: TimelineState,
    pub clip_list_ui: ClipListUiState,
    pub show_clip_list: bool,
    pub scrub_speed: f32,

    // Relaxed broadcast PPM ballistics + 1980s 7-segment LED readout
    meter_ballistics: BroadcastMeterBallistics,
    last_frame_instant: Instant,
    /// Active background export / render job displayed as a centered progress bar in bottom status bar
    bg_job: Option<BgJob>,

    // Live recording buffer & Arm state (R = Arm Rec, T = Arm Rec from Marker, then Space!)
    rec_arm: RecArmState,
    active_rec: Option<ActiveRecording>,

    // Dialogs & status
    status_message: String,
    show_audio_settings: bool,
    show_normalize_dialog: bool,
    show_goto_dialog: bool,
    goto_input: String,
    show_shortcuts_dialog: bool,
    show_user_guide: bool,
    user_guide_section: usize,
    export_options: ExportOptions,
    pending_export: Option<ExportTarget>,
    /// Separate compact windows for per-track 4-Band EQ, 1:2.4 Comp, Soft Limiter (SLM), Brickwall Limiter (LIM), Reverb (RVB), and Delay (DLY).
    open_eq_track: Option<usize>,
    open_comp_track: Option<usize>,
    open_slm_track: Option<usize>,
    open_lim_track: Option<usize>,
    open_rvb_track: Option<usize>,
    open_dly_track: Option<usize>,
    /// Separate floating window for Clip-Based Processing (`FX` button in clip header): `(track_idx, clip_id)`.
    open_clip_fx: Option<(usize, u64)>,
    /// Separate compact windows for Stereo Out (Master Bus) EQ, Comp, and Broadcast Limiter.
    open_master_eq: bool,
    open_master_comp: bool,
    open_master_limiter: bool,

    // Cached device lists for Audio Settings dialog
    output_devices: Vec<String>,
    input_devices: Vec<String>,
    selected_output_dev: String,
    selected_input_dev: String,
    input_monitor: bool,
    /// When enabled (File → Clip List Backup), every clip exported to the Clip List is
    /// automatically backed up as a fast 96 kbps MP3 with a random filename inside
    /// `<OBAE_dir>/BACKUP/<d-m-y>/`.
    cliplist_backup_enabled: bool,
    /// Writes a small marker to the OS text clipboard on Copy/Cut so egui-winit always
    /// dispatches `Event::Paste` on Cmd/Ctrl+V even if the OS clipboard was previously empty.
    sync_os_clipboard_marker: bool,
    /// True when the most recent Copy action copied selected automation points (so Cmd/Ctrl+V pastes automation).
    last_copy_was_auto: bool,
    /// Unsaved project exit confirmation modal state.
    show_exit_confirm_dialog: bool,
    allow_close_confirmed: bool,
    /// Accessibility / Low-Vision global UI scale factor (1.00 ..= 1.50), persisted across restarts.
    ui_scale: f32,
    /// Crash recovery modal shown at startup when the previous session exited uncleanly.
    pending_recovery: Option<PendingRecoveryInfo>,
    /// Guards background recovery autosave thread so snapshots never overlap or stall the UI.
    autosave_in_flight: Arc<AtomicBool>,
    autosave_dirty_seq: u64,
    last_autosaved_seq: u64,
    last_autosave_instant: Instant,
    /// Last observed main window position, size, and maximized state for Save/Load Software Settings.
    last_window_pos: Option<[f32; 2]>,
    last_window_size: Option<[f32; 2]>,
    last_window_maximized: bool,
    /// Default minimal/normal view applied when creating new tracks (persisted in Software Settings).
    default_track_minimal_view: bool,
}

impl ObaeApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_modern_studio_fonts(&cc.egui_ctx);
        apply_studio_dark_theme(&cc.egui_ctx);

        let cliplist_backup_enabled = cc
            .storage
            .and_then(|s| s.get_string("obae_cliplist_backup"))
            .map(|v| v == "1")
            .unwrap_or(false);
        if cliplist_backup_enabled {
            let _ = ensure_cliplist_backup_dir();
        }

        let ui_scale = cc
            .storage
            .and_then(|s| s.get_string("obae_ui_scale"))
            .and_then(|v| v.parse::<f32>().ok())
            .map(|v| v.clamp(1.0, 1.5))
            .unwrap_or(1.0);
        cc.egui_ctx.set_zoom_factor(ui_scale);

        let project = Project::new(48000);
        let graph = PlaybackGraph::from_project(&project);
        let mut engine = AudioEngine::new(graph, None, None);
        engine.sync_routing(&project);

        let output_devices = AudioEngine::list_output_devices();
        let input_devices = AudioEngine::list_input_devices();
        let selected_output_dev = engine.output_device_name.clone();
        let selected_input_dev = engine.input_device_name.clone();

        // Detect crash / force-quit recovery data BEFORE creating the new session lock!
        let pending_recovery = detect_pending_recovery();
        write_session_lock();

        let status_message = if let Some(ref err) = engine.last_error {
            format!("Audio warning: {}", err)
        } else {
            format!(
                "Ready  •  Out: {}  •  In: {}",
                engine.output_device_name, engine.input_device_name
            )
        };

        Self {
            project,
            engine,
            timeline: TimelineState::default(),
            clip_list_ui: ClipListUiState::default(),
            show_clip_list: true,
            scrub_speed: 0.0,
            meter_ballistics: BroadcastMeterBallistics::default(),
            last_frame_instant: Instant::now(),
            bg_job: None,
            rec_arm: RecArmState::Off,
            active_rec: None,
            status_message,
            show_audio_settings: false,
            show_normalize_dialog: false,
            show_goto_dialog: false,
            goto_input: "00:00:00.00".to_string(),
            show_shortcuts_dialog: false,
            show_user_guide: false,
            user_guide_section: 0,
            export_options: ExportOptions::default(), // Default: WAV 48 kHz / 24-bit PCM
            pending_export: None,
            open_eq_track: None,
            open_comp_track: None,
            open_slm_track: None,
            open_lim_track: None,
            open_rvb_track: None,
            open_dly_track: None,
            open_clip_fx: None,
            open_master_eq: false,
            open_master_comp: false,
            open_master_limiter: false,
            output_devices,
            input_devices,
            selected_output_dev,
            selected_input_dev,
            input_monitor: false,
            cliplist_backup_enabled,
            sync_os_clipboard_marker: false,
            last_copy_was_auto: false,
            show_exit_confirm_dialog: false,
            allow_close_confirmed: false,
            ui_scale,
            pending_recovery,
            autosave_in_flight: Arc::new(AtomicBool::new(false)),
            autosave_dirty_seq: 0,
            last_autosaved_seq: 0,
            last_autosave_instant: Instant::now(),
            last_window_pos: None,
            last_window_size: None,
            last_window_maximized: false,
            default_track_minimal_view: false,
        }
    }

    fn sync_graph(&mut self) {
        self.engine.update_graph(&self.project);
        self.autosave_dirty_seq = self.autosave_dirty_seq.wrapping_add(1);
    }

    fn add_track_with_prefs(&mut self) -> Option<usize> {
        if self.project.add_track() {
            let new_t = self.project.track_count() - 1;
            if self.default_track_minimal_view {
                self.project.tracks[new_t].minimal_view = true;
            }
            Some(new_t)
        } else {
            None
        }
    }

    /// Spawn a zero-stutter background autosave snapshot for Crash Recovery when project state changed.
    fn maybe_trigger_recovery_autosave(&mut self, force_now: bool) {
        if self.pending_recovery.is_some() {
            return;
        }
        if self.autosave_dirty_seq == self.last_autosaved_seq {
            return;
        }
        let has_content = self.project.modified
            || !self.project.clip_list.is_empty()
            || self.project.tracks.iter().any(|t| !t.clips.is_empty());
        if !has_content {
            self.last_autosaved_seq = self.autosave_dirty_seq;
            return;
        }
        let min_interval = if force_now { 0.0 } else { 8.0 };
        if self.last_autosave_instant.elapsed().as_secs_f32() < min_interval {
            return;
        }
        if self.autosave_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let snap = self.project.build_recovery_snapshot();
        let flag = self.autosave_in_flight.clone();
        let autosave_dir = recovery_autosave_dir();
        self.last_autosaved_seq = self.autosave_dirty_seq;
        self.last_autosave_instant = Instant::now();
        std::thread::spawn(move || {
            let _ = snap.write_to_dir(&autosave_dir);
            flag.store(false, Ordering::Release);
        });
    }

    /// Unified crash recovery: restores the full autosaved project (tracks, clips, Clip FX, automation,
    /// Clip List) + rescues any unfinished live recording takes onto their tracks & Clip List.
    /// If `autosave.tdaw` is missing/unreadable, automatically rescues all WAV files from `media/` into Clip List!
    fn restore_recovered_project_and_audio(&mut self) {
        self.stop_all();
        let autosave_dir = recovery_autosave_dir();
        let autosave_file = autosave_dir.join("autosave.tdaw");
        let mut loaded_full_project = false;
        let mut restored_proj = if autosave_file.is_file() {
            match Project::load_project(&autosave_file) {
                Ok(mut p) => {
                    p.project_dir = None;
                    p.project_file = None;
                    p.modified = true;
                    loaded_full_project = true;
                    p
                }
                Err(_) => Project::new(self.project.sample_rate),
            }
        } else {
            Project::new(self.project.sample_rate)
        };

        let target_sr = restored_proj.sample_rate;
        let mut rescued_wav_cnt = 0usize;
        if !loaded_full_project {
            // Fallback if project JSON wasn't written yet: rescue every WAV asset into Clip List!
            let start_id = restored_proj.alloc_id();
            let rescued =
                Project::load_recovery_audio_buffers(&autosave_dir, target_sr, start_id);
            for (name, buf) in rescued {
                let id = restored_proj.alloc_id();
                let cloned = Arc::new(AudioBuffer::new(
                    id,
                    name.clone(),
                    buf.sample_rate,
                    buf.left.clone(),
                    buf.right.clone(),
                ));
                restored_proj.add_to_clip_list(cloned, Some(name), None);
                rescued_wav_cnt += 1;
            }
        }

        let rescued_live = load_rescued_live_takes(
            &recovery_live_takes_dir(),
            target_sr,
            restored_proj.alloc_id(),
        );
        let live_cnt = rescued_live.len();
        for (meta, buf) in rescued_live {
            while restored_proj.tracks.len() <= meta.track_idx
                && restored_proj.tracks.len() < MAX_TRACKS
            {
                restored_proj.add_track();
            }
            let t_idx = meta
                .track_idx
                .min(restored_proj.tracks.len().saturating_sub(1));
            let name = buf.name.clone();
            restored_proj.commit_recording(t_idx, meta.start_sample, buf.clone(), meta.mode);
            restored_proj.add_to_clip_list(buf, Some(name), None);
        }
        restored_proj.modified = true;

        self.project = restored_proj;
        self.open_clip_fx = None;
        self.open_eq_track = None;
        self.open_comp_track = None;
        self.open_slm_track = None;
        self.open_lim_track = None;
        self.open_rvb_track = None;
        self.open_dly_track = None;
        self.pending_recovery = None;
        clear_recovery_data_only();
        self.timeline.reset_track_heights();
        self.sync_graph();
        self.timeline.zoom_full_out(
            self.project.total_length(),
            self.timeline.last_tracks_rect.width().max(800.0),
        );
        self.maybe_trigger_recovery_autosave(true);
        self.set_status(if live_cnt > 0 {
            format!(
                "Restored project '{}' + {} unfinished live recording take(s) — press Save (Cmd/Ctrl+S) to keep",
                self.project.name, live_cnt
            )
        } else if !loaded_full_project && rescued_wav_cnt > 0 {
            format!(
                "Restored {} audio clip(s) into Clip List from crash recovery",
                rescued_wav_cnt
            )
        } else {
            format!(
                "Restored project '{}' & audio from crash recovery — press Save (Cmd/Ctrl+S) to keep",
                self.project.name
            )
        });
    }

    fn discard_recovery(&mut self) {
        self.pending_recovery = None;
        clear_recovery_data_only();
        self.set_status("Crash recovery cancelled — started fresh project");
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = msg.into();
    }

    fn toggle_follow_playhead(&mut self) {
        self.timeline.follow_playhead = !self.timeline.follow_playhead;
        let is_recording = matches!(
            self.engine.shared.get_status(),
            TransportStatus::Recording | TransportStatus::RecordingPreRoll
        );
        if self.timeline.follow_playhead {
            let vp_w = self.timeline.last_tracks_rect.width().max(800.0);
            self.timeline
                .snap_follow_to_playhead(self.project.playhead, vp_w, is_recording);
            self.set_status("Follow Playhead: ON (`)");
        } else {
            self.set_status("Follow Playhead: OFF (`) — free scroll");
        }
    }

    fn is_recording_active(&self) -> bool {
        self.active_rec.is_some()
            || matches!(
                self.engine.shared.get_status(),
                TransportStatus::Recording | TransportStatus::RecordingPreRoll
            )
    }

    // -------------------------------------------------------------------------
    // Transport & QEP Advanced Playback Operations
    // -------------------------------------------------------------------------

    fn stop_all(&mut self) {
        self.engine.send(TransportCommand::Stop);
        self.scrub_speed = 0.0;
        self.rec_arm = RecArmState::Off;
        self.finish_active_recording();
    }

    fn play_normal(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording in progress — press Space to stop");
            return;
        }
        self.scrub_speed = 0.0;
        let loop_range = if self.project.loop_enabled {
            self.project.selection_range()
        } else {
            None
        };
        self.engine.send(TransportCommand::PlayNormal {
            from: self.project.playhead,
            loop_range,
        });
    }

    fn play_stop_or_roll_record(&mut self) {
        let st = self.engine.shared.get_status();
        if st != TransportStatus::Stopped {
            self.stop_all();
            return;
        }
        match self.rec_arm {
            RecArmState::ArmedNormal => {
                self.rec_arm = RecArmState::Off;
                self.start_recording(false);
            }
            RecArmState::ArmedFromMarker => {
                self.rec_arm = RecArmState::Off;
                self.start_recording(true);
            }
            RecArmState::Off => {
                self.play_normal();
            }
        }
    }

    fn toggle_arm_record(&mut self, from_marker: bool) {
        if self.is_recording_active() {
            self.set_status("● Recording in progress — press Space to stop");
            return;
        }
        let target = if from_marker {
            RecArmState::ArmedFromMarker
        } else {
            RecArmState::ArmedNormal
        };
        if self.rec_arm == target {
            self.rec_arm = RecArmState::Off;
            self.set_status("Record disarmed");
            return;
        }
        // Collect all armed tracks (if none armed yet, auto-arm focused track so R/T -> Space works seamlessly!)
        let mut armed_tracks: Vec<usize> = self
            .project
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| if t.arm { Some(i) } else { None })
            .collect();
        if armed_tracks.is_empty() {
            self.project.tracks[self.project.focused_track].arm = true;
            armed_tracks.push(self.project.focused_track);
            self.engine.sync_routing(&self.project);
        }
        let tracks_lbl = armed_tracks
            .iter()
            .map(|i| format!("T{}", i + 1))
            .collect::<Vec<_>>()
            .join("+");

        if from_marker {
            if let Some(m) = self.project.next_marker_for_punch_in(self.project.playhead) {
                self.rec_arm = RecArmState::ArmedFromMarker;
                self.set_status(format!(
                    "● REC FROM MARKER ARMED on {} (punch-in at {}) — press Space to roll",
                    tracks_lbl,
                    format_timecode_full(m, self.project.sample_rate)
                ));
            } else {
                self.set_status(
                    "No marker at or after Playhead — press M to drop a marker first!",
                );
            }
        } else {
            self.rec_arm = RecArmState::ArmedNormal;
            self.set_status(format!(
                "● REC ARMED on {} ({:?}) — press Space to start recording",
                tracks_lbl,
                self.project.record_mode
            ));
        }
    }

    /// `Enter`: alternates Playhead between Selection Start marker (`sel_start`) and Track Beginning (`0`).
    fn enter_return_toggle(&mut self) {
        if self.is_recording_active() {
            return;
        }
        let vp_w = self.timeline.last_tracks_rect.width().max(800.0);
        let start = self.project.sel_start;
        let target = if start > 0 && self.project.playhead != start {
            start
        } else {
            0
        };
        self.project.playhead = target;
        self.engine.send(TransportCommand::Seek(target));
        self.timeline.ensure_visible(target, vp_w);
    }

    /// `1`: Play Selection (`Start → End`)
    fn play_selection(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        let Some((s, e)) = self.project.selection_range() else {
            self.set_status("No selection set (use Ctrl+Enter / Alt+Enter or drag on track)");
            return;
        };
        self.engine.send(TransportCommand::PlaySelection {
            start: s,
            end: e,
            loop_enabled: self.project.loop_enabled,
        });
    }

    /// `2`: Play Over Selection (`Start-T → Start`, seamless micro-crossfade jump, `End → End+T`)
    fn play_over_selection(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        let Some((s, e)) = self.project.selection_range() else {
            self.set_status("No selection set for Play Over Selection");
            return;
        };
        let t = self.project.audition_samples();
        let pre_start = s.saturating_sub(t);
        let post_end = (e + t).min(self.project.total_length());
        self.engine.send(TransportCommand::PlayOverSelection {
            pre_start,
            sel_start: s,
            sel_end: e,
            post_end,
            loop_enabled: self.project.loop_enabled,
        });
    }

    /// `3`: Play Before Selection (`Start-T → Start`)
    fn play_before_selection(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        let s = self.project.sel_start.min(self.project.sel_end);
        let t = self.project.audition_samples();
        let start = s.saturating_sub(t);
        if s <= start {
            self.set_status("Selection Start is at 00:00:00.00");
            return;
        }
        self.engine.send(TransportCommand::PlayRange {
            start,
            end: s,
            loop_enabled: self.project.loop_enabled,
        });
    }

    /// `4`: Play After Selection (`End → End+T`)
    fn play_after_selection(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        let e = self.project.sel_start.max(self.project.sel_end);
        let t = self.project.audition_samples();
        let end = (e + t).min(self.project.total_length());
        if end <= e {
            return;
        }
        self.engine.send(TransportCommand::PlayRange {
            start: e,
            end,
            loop_enabled: self.project.loop_enabled,
        });
    }

    /// `5`: Play Start of Selection (`Start → min(End, Start+T)`)
    fn play_start_of_selection(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        let Some((s, e)) = self.project.selection_range() else {
            return;
        };
        let t = self.project.audition_samples();
        let end = (s + t).min(e);
        self.engine.send(TransportCommand::PlayRange {
            start: s,
            end,
            loop_enabled: self.project.loop_enabled,
        });
    }

    /// `6`: Play End of Selection (`max(Start, End-T) → End`)
    fn play_end_of_selection(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        let Some((s, e)) = self.project.selection_range() else {
            return;
        };
        let t = self.project.audition_samples();
        let start = e.saturating_sub(t).max(s);
        self.engine.send(TransportCommand::PlayRange {
            start,
            end: e,
            loop_enabled: self.project.loop_enabled,
        });
    }

    /// `Ctrl+J`: Audition Jump — start playing `T` seconds before selection continuously
    fn audition_jump(&mut self) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        let s = self.project.sel_start.min(self.project.sel_end);
        let t = self.project.audition_samples();
        let start = s.saturating_sub(t);
        self.project.playhead = start;
        self.engine.send(TransportCommand::PlayNormal {
            from: start,
            loop_range: None,
        });
    }

    /// Start direct Record at Playhead or **Record from Next Marker** across ALL armed tracks simultaneously.
    fn start_recording(&mut self, from_next_marker: bool) {
        if self.active_rec.is_some() {
            self.stop_all();
            return;
        }

        // Gather all armed tracks (if none armed, auto-arm focused track)
        let mut armed_indices: Vec<usize> = self
            .project
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| if t.arm { Some(i) } else { None })
            .collect();
        if armed_indices.is_empty() {
            self.project.tracks[self.project.focused_track].arm = true;
            armed_indices.push(self.project.focused_track);
        }

        let punch_in_marker = if from_next_marker {
            match self.project.next_marker_for_punch_in(self.project.playhead) {
                Some(m) => Some(m),
                None => {
                    self.set_status(
                        "No marker at or after Playhead — press M to drop a marker first!",
                    );
                    return;
                }
            }
        } else {
            None
        };

        self.engine.sync_routing(&self.project);
        self.engine.clear_all_recorded_buffers();

        let hw_sr = self.engine.shared.input_sample_rate.load(Ordering::Relaxed);
        let lb_sr = self.engine.shared.loopback_sample_rate.load(Ordering::Relaxed);
        let mode = self.project.record_mode;
        let from = self.project.playhead;
        let immediate = punch_in_marker.map(|m| m <= from).unwrap_or(true);
        let armed_mask: u32 = armed_indices.iter().fold(0_u32, |acc, &i| acc | (1_u32 << i));

        let tracks: Vec<ActiveTrackRec> = armed_indices
            .iter()
            .map(|&idx| {
                let is_loopback = self.project.tracks[idx].input_loopback;
                let is_stereo = if is_loopback {
                    true
                } else {
                    self.project.tracks[idx].input_stereo
                };
                let tr_sr = if is_loopback {
                    if lb_sr > 0 { lb_sr } else { self.project.sample_rate }
                } else {
                    if hw_sr > 0 { hw_sr } else { self.project.sample_rate }
                };
                ActiveTrackRec {
                    track_idx: idx,
                    is_stereo,
                    is_loopback,
                    input_sr: tr_sr,
                    raw_l: Vec::with_capacity(tr_sr as usize * 30),
                    raw_r: Vec::with_capacity(tr_sr as usize * 30),
                    flushed_samples: 0,
                }
            })
            .collect();

        clear_live_takes_dir();
        self.active_rec = Some(ActiveRecording {
            mode,
            tracks,
            punched_in: immediate,
            start_sample: punch_in_marker.unwrap_or(from),
            last_flush: Instant::now(),
        });

        self.engine.send(TransportCommand::StartRecord {
            from,
            armed_mask,
            mode,
            punch_in_marker,
        });

        let tracks_lbl = armed_indices
            .iter()
            .map(|i| format!("T{}", i + 1))
            .collect::<Vec<_>>()
            .join("+");

        if let Some(m) = punch_in_marker {
            self.set_status(format!(
                "Record from Marker ({:?}) on {} — Pre-roll until {}",
                mode,
                tracks_lbl,
                format_timecode_full(m, self.project.sample_rate)
            ));
        } else {
            self.set_status(format!(
                "Recording ({:?}) on {} from {}",
                mode,
                tracks_lbl,
                format_timecode_full(from, self.project.sample_rate)
            ));
        }
    }

    fn finish_active_recording(&mut self) {
        let Some(mut rec) = self.active_rec.take() else {
            return;
        };

        let target_sr = self.project.sample_rate;
        let mut committed: Vec<(usize, u64, Arc<AudioBuffer>)> = Vec::new();
        let mut max_len = 0_u64;

        for tr in &mut rec.tracks {
            self.engine
                .drain_recorded_track(tr.track_idx, &mut tr.raw_l, &mut tr.raw_r);
            if tr.raw_l.is_empty() {
                continue;
            }
            let raw_l = std::mem::take(&mut tr.raw_l);
            let raw_r = std::mem::take(&mut tr.raw_r);

            let (final_l, final_r) = if tr.input_sr != target_sr {
                match media::resample_audio(
                    raw_l,
                    if tr.is_stereo { Some(raw_r) } else { None },
                    tr.input_sr,
                    target_sr,
                ) {
                    Ok(pair) => pair,
                    Err(e) => {
                        self.set_status(format!("Resample recording error: {}", e));
                        continue;
                    }
                }
            } else {
                (raw_l, if tr.is_stereo { Some(raw_r) } else { None })
            };

            let id = self.project.alloc_id();
            let ch_tag = if tr.is_loopback {
                "Loopback"
            } else if tr.is_stereo {
                "ST"
            } else {
                "MO"
            };
            let name = format!("Rec T{} ({})_{}", tr.track_idx + 1, ch_tag, id);
            let len = final_l.len() as u64;
            max_len = max_len.max(len);
            let buf = Arc::new(AudioBuffer::new(id, name, target_sr, final_l, final_r));
            committed.push((tr.track_idx, rec.start_sample, buf));
        }

        if committed.is_empty() {
            clear_live_takes_dir();
            self.set_status("Recording stopped (no audio captured)");
            return;
        }

        let count = committed.len();
        self.project.commit_multi_recording(&committed, rec.mode);
        self.project.playhead = rec.start_sample + max_len;
        clear_live_takes_dir();
        self.sync_graph();
        // Immediately capture a background crash-recovery snapshot of the freshly recorded take(s)!
        self.maybe_trigger_recovery_autosave(true);
        self.set_status(format!(
            "Recorded {} track(s) ({}) in {:?} mode",
            count,
            format_timecode_full(max_len, target_sr),
            rec.mode
        ));
    }

    // -------------------------------------------------------------------------
    // File Import / Export & Session Persistence
    // -------------------------------------------------------------------------

    fn import_files_to_clip_list(&mut self, paths: Vec<PathBuf>) {
        let mut count = 0;
        for path in paths {
            let id = self.project.alloc_id();
            match media::load_audio_file(&path, id, self.project.sample_rate) {
                Ok(buf) => {
                    let name = buf.name.clone();
                    self.project
                        .add_to_clip_list(Arc::new(buf), Some(name), Some(path));
                    count += 1;
                }
                Err(e) => self.set_status(format!("Import error: {}", e)),
            }
        }
        if count > 0 {
            self.autosave_dirty_seq = self.autosave_dirty_seq.wrapping_add(1);
            self.set_status(format!(
                "Imported {} file(s) to Clip List ({} Hz)",
                count, self.project.sample_rate
            ));
        }
    }

    fn import_files_onto_track(&mut self, paths: Vec<PathBuf>, track_idx: usize, mut pos: u64) {
        for path in paths {
            let id = self.project.alloc_id();
            match media::load_audio_file(&path, id, self.project.sample_rate) {
                Ok(buf) => {
                    let len = buf.len();
                    let name = buf.name.clone();
                    let arc = Arc::new(buf);
                    // Also add reference to Clip List for fast reuse (QEP workflow!)
                    self.project
                        .add_to_clip_list(arc.clone(), Some(name.clone()), Some(path));
                    self.project
                        .insert_buffer_on_track(track_idx, pos, arc, name.clone());
                    pos += len;
                    self.sync_graph();
                    self.set_status(format!(
                        "Loaded '{}' onto Track {} ({} Hz)",
                        name,
                        track_idx + 1,
                        self.project.sample_rate
                    ));
                }
                Err(e) => self.set_status(format!("Import error: {}", e)),
            }
        }
    }

    fn open_audio_dialog(&mut self, onto_focused_track: bool) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "Audio Files",
                &[
                    "wav", "mp3", "mp2", "aif", "aiff", "caf", "m4a", "aac", "flac", "ogg",
                ],
            )
            .pick_files()
        {
            if onto_focused_track {
                let t = self.project.focused_track;
                let p = self.project.playhead;
                self.import_files_onto_track(paths, t, p);
            } else {
                self.import_files_to_clip_list(paths);
            }
        }
    }

    fn open_audio_dialog_at(&mut self, track_idx: usize, pos: u64) {
        if let Some(paths) = rfd::FileDialog::new()
            .set_title(format!("Import Audio to Track {}...", track_idx + 1))
            .add_filter(
                "Audio Files",
                &[
                    "wav", "mp3", "mp2", "aif", "aiff", "caf", "m4a", "aac", "flac", "ogg",
                ],
            )
            .pick_files()
        {
            self.project.focused_track = track_idx;
            self.import_files_onto_track(paths, track_idx, pos);
        }
    }

    /// Open the configurable Export Settings dialog (default: WAV 48 kHz / 24-bit).
    fn open_export_dialog(&mut self, buf: Arc<AudioBuffer>, default_name: String) {
        self.pending_export = Some(ExportTarget::Single(buf, default_name));
    }

    fn open_bulk_export_dialog(&mut self, items: Vec<(Arc<AudioBuffer>, String)>) {
        if items.len() == 1 {
            let (b, n) = items.into_iter().next().unwrap();
            self.open_export_dialog(b, n);
        } else if !items.is_empty() {
            self.pending_export = Some(ExportTarget::Bulk(items));
        }
    }

    fn sanitize_filename(name: &str) -> String {
        let cleaned: String = name
            .trim()
            .chars()
            .map(|c| match c {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                _ => c,
            })
            .collect();
        if cleaned.is_empty() {
            "Clip".to_string()
        } else {
            cleaned
        }
    }

    fn execute_bulk_export_save(&mut self, items: Vec<(Arc<AudioBuffer>, String)>) {
        if self.bg_job.is_some() {
            self.set_status("Another export/render is already in progress...");
            return;
        }
        if items.is_empty() {
            return;
        }
        if let Some(dir) = rfd::FileDialog::new()
            .set_title(format!("Choose Folder for Bulk Export ({} clips)", items.len()))
            .pick_folder()
        {
            let ext = self.export_options.format.extension().to_string();
            let opts = self.export_options;
            let total = items.len();
            let label = format!("Bulk Export ({} files)", total);
            let progress = Arc::new(AtomicU32::new(0));
            let prog_bg = progress.clone();
            let (tx, rx) = mpsc::channel();
            self.set_status(format!(
                "Bulk exporting {} clips to {}...",
                total,
                dir.display()
            ));

            std::thread::spawn(move || {
                let mut used_names: std::collections::HashMap<String, usize> =
                    std::collections::HashMap::new();
                let mut ok_count = 0_usize;
                let mut last_err: Option<String> = None;

                for (idx, (buf, raw_name)) in items.into_iter().enumerate() {
                    let base = Self::sanitize_filename(&raw_name);
                    let key = base.to_lowercase();
                    let counter = used_names.entry(key).or_insert(0);
                    *counter += 1;
                    let final_stem = if *counter == 1 {
                        base
                    } else {
                        format!("{}_{}", base, *counter)
                    };
                    let path = dir.join(format!("{}.{}", final_stem, ext));

                    let sub_prog = Arc::new(AtomicU32::new(0));
                    let p0 = ((idx as f32 / total as f32) * 1000.0) as u32;
                    let p1 = (((idx + 1) as f32 / total as f32) * 1000.0) as u32;
                    prog_bg.store(p0, Ordering::Relaxed);

                    match media::export_audio_progress(&path, &buf, &opts, Some(&sub_prog)) {
                        Ok(()) => ok_count += 1,
                        Err(e) => last_err = Some(format!("{}: {}", final_stem, e)),
                    }
                    prog_bg.store(p1.min(1000), Ordering::Relaxed);
                }

                let status_msg = if let Some(err) = last_err {
                    format!(
                        "Bulk exported {}/{} files to {} (error: {})",
                        ok_count,
                        total,
                        dir.display(),
                        err
                    )
                } else {
                    format!(
                        "Bulk exported {} .{} files to {}",
                        ok_count,
                        ext,
                        dir.display()
                    )
                };
                let _ = tx.send(BgJobResult::ExportDone { status_msg });
            });

            self.bg_job = Some(BgJob {
                label,
                progress,
                rx,
            });
        }
    }

    fn execute_export_save(&mut self, buf: Arc<AudioBuffer>, default_name: &str) {
        if self.bg_job.is_some() {
            self.set_status("Another export/render is already in progress...");
            return;
        }
        let ext = self.export_options.format.extension();
        let filter_lbl = self.export_options.format.label();
        if let Some(mut path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.{}", default_name, ext))
            .add_filter(filter_lbl, &[ext])
            .save_file()
        {
            if path.extension().is_none() {
                path.set_extension(ext);
            }
            let opts = self.export_options;
            let detail = match opts.format {
                ExportFormat::Wav => format!(
                    "WAV {} Hz / {}",
                    opts.sample_rate,
                    opts.wav_bit_depth.label()
                ),
                ExportFormat::Mp3 => format!(
                    "MP3 {} Hz / {} kbps",
                    opts.sample_rate.min(48000),
                    opts.mp3_bitrate_kbps
                ),
                #[cfg(target_os = "macos")]
                other => format!("{} {} Hz", other.label(), opts.sample_rate),
            };
            let label = format!("Exporting .{}...", ext);
            let progress = Arc::new(AtomicU32::new(0));
            let prog_bg = progress.clone();
            let (tx, rx) = mpsc::channel();
            self.set_status(format!("Exporting {}...", path.display()));
            std::thread::spawn(move || {
                let status_msg =
                    match media::export_audio_progress(&path, &buf, &opts, Some(&prog_bg)) {
                        Ok(()) => format!("Exported {} ({})", path.display(), detail),
                        Err(e) => format!("Export failed: {}", e),
                    };
                let _ = tx.send(BgJobResult::ExportDone { status_msg });
            });
            self.bg_job = Some(BgJob { label, progress, rx });
        }
    }

    fn start_bg_copy_selection_to_clip_list(&mut self) {
        if self.bg_job.is_some() {
            self.set_status("Another render/export is already running...");
            return;
        }
        let Some((start, end)) = self.project.selection_range() else {
            return;
        };
        let sel_tracks = self.project.active_selected_tracks();
        let multi = sel_tracks.len() > 1;
        let lbl = self.project.selected_tracks_label();
        let clip_name = if multi {
            format!("Sum {} ({})", lbl, self.project.clip_list.len() + 1)
        } else {
            format!("Clip {}", self.project.clip_list.len() + 1)
        };
        let job_label = if multi {
            format!("Sum {} → Clip List", lbl)
        } else {
            "Selection → Clip List".to_string()
        };
        let status_done = if multi {
            format!("Summed {} selection → Clip List (F9)", lbl)
        } else {
            "Copied selection to Clip List (F9)".to_string()
        };

        let tracks_snap = self.project.tracks.clone();
        let master_cfg = self.project.master;
        let sr = self.project.sample_rate;
        let buf_id = self.project.alloc_id_public();
        let progress = Arc::new(AtomicU32::new(0));
        let prog_bg = progress.clone();
        let (tx, rx) = mpsc::channel();
        self.set_status(format!("Rendering {}...", job_label));

        std::thread::spawn(move || {
            let buf = Project::render_tracks_sum_range_bg(
                &tracks_snap,
                &sel_tracks,
                sr,
                start,
                end,
                true,
                Some(master_cfg),
                clip_name.clone(),
                buf_id,
                Some(&prog_bg),
                0,
                1000,
            );
            let _ = tx.send(BgJobResult::AddClipListItem {
                buffer: Arc::new(buf),
                name: clip_name,
                status_msg: status_done,
            });
        });
        self.bg_job = Some(BgJob {
            label: job_label,
            progress,
            rx,
        });
    }

    fn start_bg_copy_inverted_to_clip_list(&mut self) {
        if self.bg_job.is_some() {
            self.set_status("Another render/export is already running...");
            return;
        }
        let Some((start, end)) = self.project.selection_range() else {
            return;
        };
        let sel_tracks = self.project.active_selected_tracks();
        let track_end = sel_tracks
            .iter()
            .filter_map(|&ti| self.project.tracks.get(ti))
            .map(|tr| tr.end_sample())
            .max()
            .unwrap_or(0);
        if track_end == 0 {
            return;
        }
        let multi = sel_tracks.len() > 1;
        let lbl = self.project.selected_tracks_label();
        let clip_name = if multi {
            format!("InvSum {} ({})", lbl, self.project.clip_list.len() + 1)
        } else {
            format!("InvClip {}", self.project.clip_list.len() + 1)
        };
        let job_label = if multi {
            format!("InvSum {} → Clip List", lbl)
        } else {
            "Inverted → Clip List".to_string()
        };
        let status_done = if multi {
            format!("Summed {} inverted selection → Clip List (Shift+F9)", lbl)
        } else {
            "Copied inverted selection to Clip List (Shift+F9)".to_string()
        };

        let tracks_snap = self.project.tracks.clone();
        let master_cfg = self.project.master;
        let sr = self.project.sample_rate;
        let id1 = self.project.alloc_id_public();
        let id2 = self.project.alloc_id_public();
        let id_out = self.project.alloc_id_public();
        let progress = Arc::new(AtomicU32::new(0));
        let prog_bg = progress.clone();
        let (tx, rx) = mpsc::channel();
        self.set_status(format!("Rendering {}...", job_label));

        std::thread::spawn(move || {
            let part1 = if start > 0 {
                Some(Project::render_tracks_sum_range_bg(
                    &tracks_snap,
                    &sel_tracks,
                    sr,
                    0,
                    start.min(track_end),
                    true,
                    Some(master_cfg),
                    "p1".to_string(),
                    id1,
                    Some(&prog_bg),
                    0,
                    480,
                ))
            } else {
                None
            };
            let part2 = if end < track_end {
                Some(Project::render_tracks_sum_range_bg(
                    &tracks_snap,
                    &sel_tracks,
                    sr,
                    end,
                    track_end,
                    true,
                    Some(master_cfg),
                    "p2".to_string(),
                    id2,
                    Some(&prog_bg),
                    480,
                    960,
                ))
            } else {
                None
            };

            let mut left = Vec::new();
            let mut right = Vec::new();
            let mut stereo = false;
            if let Some(ref b) = part1 {
                stereo |= b.is_stereo();
            }
            if let Some(ref b) = part2 {
                stereo |= b.is_stereo();
            }
            for part in [part1, part2].into_iter().flatten() {
                left.extend_from_slice(&part.left);
                if stereo {
                    if let Some(ref rv) = part.right {
                        right.extend_from_slice(rv);
                    } else {
                        right.extend_from_slice(&part.left);
                    }
                }
            }
            prog_bg.store(1000, Ordering::Relaxed);
            let buf = AudioBuffer::new(
                id_out,
                clip_name.clone(),
                sr,
                left,
                if stereo { Some(right) } else { None },
            );
            let _ = tx.send(BgJobResult::AddClipListItem {
                buffer: Arc::new(buf),
                name: clip_name,
                status_msg: status_done,
            });
        });
        self.bg_job = Some(BgJob {
            label: job_label,
            progress,
            rx,
        });
    }

    fn start_bg_make_track_mono(&mut self, track_idx: usize, src: MonoSource) {
        if self.bg_job.is_some() {
            self.set_status("Another render/export is already running...");
            return;
        }
        if track_idx >= self.project.tracks.len() {
            return;
        }
        let end = self.project.tracks[track_idx].end_sample();
        if end == 0 {
            return;
        }
        let base_name = format!(
            "T{}_{}",
            track_idx + 1,
            self.project.tracks[track_idx].name.replace(' ', "")
        );
        let tracks_snap = self.project.tracks.clone();
        let master_cfg = self.project.master;
        let sr = self.project.sample_rate;
        let tmp_id = self.project.alloc_id_public();
        let mono_id = self.project.alloc_id_public();
        let job_label = format!("T{} Mono ({}) → Clip List", track_idx + 1, src.label());
        let progress = Arc::new(AtomicU32::new(0));
        let prog_bg = progress.clone();
        let (tx, rx) = mpsc::channel();
        self.set_status(format!("Rendering {}...", job_label));

        std::thread::spawn(move || {
            let rendered = Project::render_tracks_sum_range_bg(
                &tracks_snap,
                &[track_idx],
                sr,
                0,
                end,
                true,
                Some(master_cfg),
                base_name.clone(),
                tmp_id,
                Some(&prog_bg),
                0,
                750,
            );
            let mono_buf = Project::extract_mono_buffer_bg(
                &rendered,
                src,
                &base_name,
                mono_id,
                Some(&prog_bg),
                750,
                1000,
            );
            let name = mono_buf.name.clone();
            let status_msg = format!(
                "Added '{}' to Clip List (Track {} {})",
                name,
                track_idx + 1,
                src.label()
            );
            let _ = tx.send(BgJobResult::AddClipListItem {
                buffer: mono_buf,
                name,
                status_msg,
            });
        });
        self.bg_job = Some(BgJob {
            label: job_label,
            progress,
            rx,
        });
    }

    fn export_mixdown_dialog(&mut self) {
        if self.bg_job.is_some() {
            self.set_status("Another render/export is already running...");
            return;
        }
        let end = self.project.content_end();
        if end == 0 {
            self.set_status("Nothing to export — tracks are empty");
            return;
        }
        let any_solo = self.project.tracks.iter().any(|t| t.solo);
        let active_indices: Vec<usize> = self
            .project
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.mute && (!any_solo || t.solo))
            .map(|(i, _)| i)
            .collect();
        if active_indices.is_empty() {
            self.set_status("Nothing to export — all tracks are muted");
            return;
        }
        let tracks_snap = self.project.tracks.clone();
        let master_cfg = self.project.master;
        let sr = self.project.sample_rate;
        let name = format!("{}_mix", self.project.name);
        let buf_id = self.project.alloc_id_public();
        let progress = Arc::new(AtomicU32::new(0));
        let prog_bg = progress.clone();
        let (tx, rx) = mpsc::channel();
        self.set_status("Rendering project mixdown...");

        std::thread::spawn(move || {
            let mix = Project::render_tracks_sum_range_bg(
                &tracks_snap,
                &active_indices,
                sr,
                0,
                end,
                true,
                Some(master_cfg),
                name.clone(),
                buf_id,
                Some(&prog_bg),
                0,
                1000,
            );
            let _ = tx.send(BgJobResult::OpenExportDialog {
                buffer: Arc::new(mix),
                default_name: name,
            });
        });
        self.bg_job = Some(BgJob {
            label: "Rendering Mixdown".to_string(),
            progress,
            rx,
        });
    }

    fn save_project_dialog(&mut self, save_as: bool) -> bool {
        let target_path = if !save_as {
            self.project.project_file.clone()
        } else {
            None
        }
        .or_else(|| {
            rfd::FileDialog::new()
                .set_title("Save TinyDAW Project (.tdaw)")
                .add_filter("TinyDAW Project", &["tdaw", "obae"])
                .set_file_name(format!("{}.tdaw", self.project.name))
                .save_file()
        });

        if let Some(mut path) = target_path {
            let ext = path.extension().and_then(|e| e.to_str());
            let valid_ext = ext
                .map(|e| e.eq_ignore_ascii_case("tdaw") || e.eq_ignore_ascii_case("obae"))
                .unwrap_or(false);
            if !valid_ext {
                path.set_extension("tdaw");
            }
            match self.project.save_project(&path) {
                Ok(saved_file) => {
                    self.set_status(format!("Saved project: {}", saved_file.display()));
                    return true;
                }
                Err(e) => self.set_status(format!("Save error: {}", e)),
            }
        }
        false
    }

    fn open_project_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open TinyDAW Project (.tdaw / .obae)")
            .add_filter("TinyDAW Project", &["tdaw", "obae", "json"])
            .pick_file()
        {
            self.stop_all();
            match Project::load_project(&path) {
                Ok(proj) => {
                    self.project = proj;
                    self.open_clip_fx = None;
                    self.sync_graph();
                    self.timeline.zoom_full_out(
                        self.project.total_length(),
                        self.timeline.last_tracks_rect.width().max(800.0),
                    );
                    self.set_status(format!("Opened project: {}", path.display()));
                }
                Err(e) => self.set_status(format!("Open project error: {}", e)),
            }
        }
    }

    fn collect_software_settings(&self) -> TinyDawSettings {
        let track_minimal_views: Vec<bool> =
            self.project.tracks.iter().map(|t| t.minimal_view).collect();
        let all_minimal = !track_minimal_views.is_empty() && track_minimal_views.iter().all(|&m| m);
        let track_syncs: Vec<bool> = self.project.tracks.iter().map(|t| t.sync).collect();
        TinyDawSettings {
            selected_output_dev: self.selected_output_dev.clone(),
            selected_input_dev: self.selected_input_dev.clone(),
            input_monitor: self.input_monitor,
            sample_rate: self.project.sample_rate,
            audition_secs: self.project.audition_secs,
            micro_crossfade_ms: self.project.micro_crossfade_ms,
            auto_overlap_xfade: self.project.auto_overlap_xfade,
            record_mode: self.project.record_mode,
            snap_enabled: self.project.snap_enabled,
            loop_enabled: self.project.loop_enabled,
            normalize_target_db: self.project.normalize_target_db,
            ui_scale: self.ui_scale,
            show_clip_list: self.show_clip_list,
            show_automation: self.timeline.show_automation,
            follow_playhead: self.timeline.follow_playhead,
            show_stereo_out: self.timeline.show_stereo_out,
            stereo_out_minimized: self.timeline.stereo_out_minimized,
            cliplist_backup_enabled: self.cliplist_backup_enabled,
            export_options: self.export_options,
            default_track_minimal_view: all_minimal || self.default_track_minimal_view,
            track_minimal_views,
            track_syncs,
            track_heights: self.timeline.track_heights.clone(),
            vertical_zoom: self.timeline.vertical_zoom,
            samples_per_px: self.timeline.samples_per_px,
            window_pos: self.last_window_pos,
            window_size: self.last_window_size,
            window_maximized: self.last_window_maximized,
        }
    }

    fn apply_software_settings(&mut self, cfg: TinyDawSettings, ctx: &egui::Context) {
        let mut audio_changed = false;
        if !cfg.selected_output_dev.is_empty() && cfg.selected_output_dev != self.selected_output_dev {
            self.selected_output_dev = cfg.selected_output_dev;
            audio_changed = true;
        }
        if !cfg.selected_input_dev.is_empty() && cfg.selected_input_dev != self.selected_input_dev {
            self.selected_input_dev = cfg.selected_input_dev;
            audio_changed = true;
        }
        self.input_monitor = cfg.input_monitor;
        self.engine
            .shared
            .input_monitor_enabled
            .store(self.input_monitor, Ordering::Relaxed);
        if matches!(cfg.sample_rate, 44100 | 48000 | 96000) {
            self.project.sample_rate = cfg.sample_rate;
        }
        self.project.audition_secs = cfg.audition_secs.clamp(0.5, 10.0);
        self.project.micro_crossfade_ms = cfg.micro_crossfade_ms.clamp(0.0, 2000.0);
        self.project.auto_overlap_xfade = cfg.auto_overlap_xfade;
        self.project.record_mode = cfg.record_mode;
        self.project.snap_enabled = cfg.snap_enabled;
        self.project.loop_enabled = cfg.loop_enabled;
        self.project.normalize_target_db = cfg.normalize_target_db.clamp(-24.0, 0.0);

        self.ui_scale = cfg.ui_scale.clamp(0.9, 1.6);
        ctx.set_zoom_factor(self.ui_scale);
        self.show_clip_list = cfg.show_clip_list;
        self.timeline.show_automation = cfg.show_automation;
        self.timeline.follow_playhead = cfg.follow_playhead;
        self.timeline.show_stereo_out = cfg.show_stereo_out;
        self.timeline.stereo_out_minimized = cfg.stereo_out_minimized;
        self.cliplist_backup_enabled = cfg.cliplist_backup_enabled;
        if self.cliplist_backup_enabled {
            let _ = ensure_cliplist_backup_dir();
        }
        self.export_options = cfg.export_options;

        // Restore per-track minimal/normal view, sync flags, track heights, and waveform zooms
        self.default_track_minimal_view = cfg.default_track_minimal_view;
        for (i, tr) in self.project.tracks.iter_mut().enumerate() {
            if let Some(&m) = cfg.track_minimal_views.get(i) {
                tr.minimal_view = m;
            } else {
                tr.minimal_view = cfg.default_track_minimal_view;
            }
            if let Some(&sy) = cfg.track_syncs.get(i) {
                tr.sync = sy;
            }
        }
        if !cfg.track_heights.is_empty() {
            self.timeline.track_heights = cfg.track_heights;
        }
        if cfg.vertical_zoom.is_finite() && cfg.vertical_zoom > 0.05 {
            self.timeline.vertical_zoom = cfg.vertical_zoom.clamp(0.25, 8.0);
        }
        if cfg.samples_per_px.is_finite() && cfg.samples_per_px >= 1.0 {
            self.timeline.samples_per_px = cfg.samples_per_px.clamp(1.0, 500_000.0);
        }

        // Restore window position, size, and maximized state cleanly
        if cfg.window_maximized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            if let Some([w, h]) = cfg.window_size {
                if w.is_finite() && h.is_finite() && w >= 800.0 && h >= 500.0 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                        w.clamp(1040.0, 7680.0),
                        h.clamp(640.0, 4320.0),
                    )));
                }
            }
            if let Some([x, y]) = cfg.window_pos {
                if x.is_finite() && y.is_finite() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(x, y)));
                }
            }
        }

        if audio_changed {
            self.recreate_audio_engine();
        } else {
            self.project.recompute_all_overlap_crossfades();
            self.sync_graph();
        }
    }

    fn save_software_settings_dialog(&mut self) {
        if let Some(mut path) = rfd::FileDialog::new()
            .set_title("Save TinyDAW Software Settings (.json)")
            .add_filter("TinyDAW Settings", &["json"])
            .set_file_name("TinyDAW_Settings.json")
            .save_file()
        {
            if path.extension().is_none() {
                path.set_extension("json");
            }
            let cfg = self.collect_software_settings();
            match serde_json::to_string_pretty(&cfg) {
                Ok(json) => match std::fs::write(&path, json) {
                    Ok(_) => self.set_status(format!("Saved software settings: {}", path.display())),
                    Err(e) => self.set_status(format!("Save settings error: {}", e)),
                },
                Err(e) => self.set_status(format!("Serialize settings error: {}", e)),
            }
        }
    }

    fn load_software_settings_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Load TinyDAW Software Settings (.json)")
            .add_filter("TinyDAW Settings", &["json"])
            .pick_file()
        {
            match std::fs::read_to_string(&path) {
                Ok(text) => match serde_json::from_str::<TinyDawSettings>(&text) {
                    Ok(cfg) => {
                        self.apply_software_settings(cfg, ctx);
                        self.set_status(format!("Loaded software settings: {}", path.display()));
                    }
                    Err(e) => self.set_status(format!("Invalid settings file: {}", e)),
                },
                Err(e) => self.set_status(format!("Read settings error: {}", e)),
            }
        }
    }

    fn backup_cliplist_buffer_if_enabled(&self, buffer: Arc<AudioBuffer>) {
        if !self.cliplist_backup_enabled || buffer.is_empty() {
            return;
        }
        spawn_cliplist_backup(buffer);
    }

    fn recreate_audio_engine(&mut self) {
        self.stop_all();
        let graph = PlaybackGraph::from_project(&self.project);
        let mut engine = AudioEngine::new(
            graph,
            Some(&self.selected_output_dev),
            Some(&self.selected_input_dev),
        );
        engine.sync_routing(&self.project);
        engine
            .shared
            .input_monitor_enabled
            .store(self.input_monitor, Ordering::Relaxed);
        let hw_in = engine.shared.input_channels();
        self.engine = engine;
        self.set_status(format!(
            "Audio updated  •  Out: {}  •  In: {} ({} ch)",
            self.engine.output_device_name, self.engine.input_device_name, hw_in
        ));
    }

    // -------------------------------------------------------------------------
    // Shortcut Execution (1-to-1 QEP)
    // -------------------------------------------------------------------------

    fn handle_shortcut(&mut self, sc: QepShortcut) {
        let vp_w = self.timeline.last_tracks_rect.width().max(800.0);
        // QEP "frame" nudge step: 24ms (authentic MPEG Layer 2 broadcast frame!) or 1ms when zoomed in
        let frame_step = if self.timeline.samples_per_px < 4.0 {
            (self.project.sample_rate as u64 / 1000).max(1) // 1ms precision when deeply zoomed
        } else {
            (self.project.sample_rate as u64 * 24) / 1000 // 24ms QEP frame
        };
        // Fast playhead nudge step for Shift + Left/Right: 0.50s normally (0.10s when deeply zoomed)
        let fast_step = if self.timeline.samples_per_px < 4.0 {
            (self.project.sample_rate as u64 / 10).max(1) // 100ms (10 stotinki)
        } else {
            (self.project.sample_rate as u64 / 2).max(1) // 500ms (50 stotinki)
        };

        match sc {
            QepShortcut::PlayStopOrRollRecord => self.play_stop_or_roll_record(),
            QepShortcut::EnterReturnToggle => {
                if !self.show_normalize_dialog {
                    self.enter_return_toggle();
                }
            }
            QepShortcut::Pause => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else {
                    self.engine.send(TransportCommand::PauseToggle);
                }
            }
            QepShortcut::StopOrDisarm => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else {
                    self.stop_all();
                }
            }
            QepShortcut::ArmRecordToggle => self.toggle_arm_record(false),
            QepShortcut::ArmRecordMarkerToggle => self.toggle_arm_record(true),
            QepShortcut::ShowShortcuts => self.show_shortcuts_dialog = !self.show_shortcuts_dialog,
            QepShortcut::LoopToggle => {
                self.project.loop_enabled = !self.project.loop_enabled;
            }
            QepShortcut::Rewind => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else {
                    self.scrub_speed = -5.0;
                    self.engine.send(TransportCommand::PlayScrub {
                        from: self.project.playhead,
                        speed: -5.0,
                    });
                }
            }
            QepShortcut::Forward => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else {
                    self.scrub_speed = 5.0;
                    self.engine.send(TransportCommand::PlayScrub {
                        from: self.project.playhead,
                        speed: 5.0,
                    });
                }
            }
            QepShortcut::ScrubDecrease => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else {
                    self.scrub_speed = (self.scrub_speed - 0.5).clamp(-2.0, 2.0);
                    if self.scrub_speed.abs() < 0.05 {
                        self.stop_all();
                    } else {
                        self.engine.send(TransportCommand::PlayScrub {
                            from: self.project.playhead,
                            speed: self.scrub_speed,
                        });
                    }
                }
            }
            QepShortcut::ScrubIncrease => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else {
                    self.scrub_speed = (self.scrub_speed + 0.5).clamp(-2.0, 2.0);
                    if self.scrub_speed.abs() < 0.05 {
                        self.stop_all();
                    } else {
                        self.engine.send(TransportCommand::PlayScrub {
                            from: self.project.playhead,
                            speed: self.scrub_speed,
                        });
                    }
                }
            }
            QepShortcut::GoToTime => {
                if !self.is_recording_active() {
                    self.goto_input =
                        format_timecode_full(self.project.playhead, self.project.sample_rate);
                    self.show_goto_dialog = true;
                }
            }

            // Advanced Playback 1..6 + F5/F6 + Ctrl+J
            QepShortcut::PlaySelection => self.play_selection(),
            QepShortcut::PlayOverSelection => self.play_over_selection(),
            QepShortcut::PlayBeforeSelection => self.play_before_selection(),
            QepShortcut::PlayAfterSelection => self.play_after_selection(),
            QepShortcut::PlayStartOfSelection => self.play_start_of_selection(),
            QepShortcut::PlayEndOfSelection => self.play_end_of_selection(),
            QepShortcut::AuditionJump => self.audition_jump(),
            QepShortcut::AuditionIncrease => {
                self.project.audition_secs = (self.project.audition_secs + 0.5).min(10.0);
                self.set_status(format!("Audition time: {:.1} s", self.project.audition_secs));
            }
            QepShortcut::AuditionDecrease => {
                self.project.audition_secs = (self.project.audition_secs - 0.5).max(0.5);
                self.set_status(format!("Audition time: {:.1} s", self.project.audition_secs));
            }

            // Clip list playback & I/O
            QepShortcut::PlayClipList => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else if let Some(id) = self.project.selected_clip_list_id {
                    self.play_clip_list_item(id);
                }
            }
            QepShortcut::PlayStopClipList => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else if self.engine.shared.get_status() == TransportStatus::ClipPreview {
                    self.stop_all();
                } else if let Some(id) = self.project.selected_clip_list_id {
                    self.play_clip_list_item(id);
                }
            }
            QepShortcut::OpenToClipList => self.open_audio_dialog(false),
            QepShortcut::SaveFromClipList => {
                self.clip_list_ui.sanitize(&self.project);
                if self.clip_list_ui.selected_ids.len() > 1 {
                    let items: Vec<(Arc<AudioBuffer>, String)> = self
                        .project
                        .clip_list
                        .iter()
                        .filter(|c| self.clip_list_ui.is_selected(c.id))
                        .map(|c| (c.buffer.clone(), c.name.clone()))
                        .collect();
                    self.open_bulk_export_dialog(items);
                } else if let Some(id) = self.project.selected_clip_list_id {
                    if let Some(item) = self.project.clip_list.iter().find(|c| c.id == id).cloned()
                    {
                        self.open_export_dialog(item.buffer, item.name);
                    }
                }
            }
            QepShortcut::RenameClip => {
                if let Some(id) = self.project.selected_clip_list_id {
                    if let Some(item) = self.project.clip_list.iter().find(|c| c.id == id) {
                        self.clip_list_ui.renaming_id = Some(id);
                        self.clip_list_ui.rename_buf = item.name.clone();
                    }
                }
            }
            QepShortcut::CopySelectionToClipList => {
                self.start_bg_copy_selection_to_clip_list();
            }
            QepShortcut::CopyInvertedToClipList => {
                self.start_bg_copy_inverted_to_clip_list();
            }

            // Three Cursors Navigation (Playhead seek keys are safely ignored while recording!)
            QepShortcut::PlayCursorPrevFrame if !self.is_recording_active() => {
                self.project.playhead = self.project.playhead.saturating_sub(frame_step);
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorNextFrame if !self.is_recording_active() => {
                self.project.playhead = self.project.playhead.saturating_add(frame_step);
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorFastPrev if !self.is_recording_active() => {
                self.project.playhead = self.project.playhead.saturating_sub(fast_step);
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorFastNext if !self.is_recording_active() => {
                self.project.playhead = self.project.playhead.saturating_add(fast_step);
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorToStart if !self.is_recording_active() => {
                self.project.playhead = self.project.sel_start;
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorToEnd if !self.is_recording_active() => {
                self.project.playhead = self.project.sel_end;
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorToBegin if !self.is_recording_active() => {
                self.project.playhead = 0;
                self.engine.send(TransportCommand::Seek(0));
                self.timeline.ensure_visible(0, vp_w);
            }
            QepShortcut::PlayCursorToProjectEnd if !self.is_recording_active() => {
                let end = self.project.content_end();
                self.project.playhead = end;
                self.engine.send(TransportCommand::Seek(end));
                self.timeline.ensure_visible(end, vp_w);
            }
            QepShortcut::PlayCursorPrevClip if !self.is_recording_active() => {
                self.project.jump_prev_clip();
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorNextClip if !self.is_recording_active() => {
                self.project.jump_next_clip();
                self.engine.send(TransportCommand::Seek(self.project.playhead));
                self.timeline.ensure_visible(self.project.playhead, vp_w);
            }
            QepShortcut::PlayCursorPrevFrame
            | QepShortcut::PlayCursorNextFrame
            | QepShortcut::PlayCursorFastPrev
            | QepShortcut::PlayCursorFastNext
            | QepShortcut::PlayCursorToStart
            | QepShortcut::PlayCursorToEnd
            | QepShortcut::PlayCursorToBegin
            | QepShortcut::PlayCursorToProjectEnd
            | QepShortcut::PlayCursorPrevClip
            | QepShortcut::PlayCursorNextClip => {}

            QepShortcut::StartCursorPrevFrame => {
                self.project.sel_start = self.project.sel_start.saturating_sub(frame_step);
            }
            QepShortcut::StartCursorNextFrame => {
                self.project.sel_start = self
                    .project
                    .sel_start
                    .saturating_add(frame_step)
                    .min(self.project.sel_end);
            }
            QepShortcut::StartCursorToPlay => {
                self.project.sel_start = self.project.playhead;
                if self.project.sel_end < self.project.sel_start {
                    self.project.sel_end = self.project.sel_start;
                }
            }
            QepShortcut::StartCursorToBegin => self.project.sel_start = 0,
            QepShortcut::StartCursorToEnd => {
                self.project.sel_start = self.project.tracks[self.project.focused_track].end_sample();
            }

            QepShortcut::EndCursorPrevFrame => {
                self.project.sel_end = self
                    .project
                    .sel_end
                    .saturating_sub(frame_step)
                    .max(self.project.sel_start);
            }
            QepShortcut::EndCursorNextFrame => {
                self.project.sel_end = self.project.sel_end.saturating_add(frame_step);
            }
            QepShortcut::EndCursorToPlay => {
                self.project.sel_end = self.project.playhead;
                if self.project.sel_end < self.project.sel_start {
                    std::mem::swap(&mut self.project.sel_start, &mut self.project.sel_end);
                }
            }
            QepShortcut::EndCursorToBegin => self.project.sel_end = 0,
            QepShortcut::EndCursorToEnd => {
                self.project.sel_end = self.project.tracks[self.project.focused_track].end_sample();
            }

            // Zoom (Up/Down coarse, Shift+Up/Down fine)
            QepShortcut::ZoomInCoarse => {
                self.timeline.zoom_around(self.project.playhead, 0.55, vp_w);
            }
            QepShortcut::ZoomOutCoarse => {
                self.timeline.zoom_around(self.project.playhead, 1.8, vp_w);
            }
            QepShortcut::ZoomInFine => {
                self.timeline.zoom_around(self.project.playhead, 0.85, vp_w);
            }
            QepShortcut::ZoomOutFine => {
                self.timeline.zoom_around(self.project.playhead, 1.18, vp_w);
            }
            QepShortcut::ToggleWaveformZoom => {
                if (self.timeline.vertical_zoom - 1.0).abs() < 0.05 {
                    self.timeline.vertical_zoom = 2.0;
                    self.set_status("Waveform Zoom: 2x");
                } else {
                    self.timeline.vertical_zoom = 1.0;
                    self.set_status("Waveform Zoom: 1x (-9 dB ref visible)");
                }
            }
            QepShortcut::ToggleFollowPlayhead => {
                self.toggle_follow_playhead();
            }

            // Live Markers
            QepShortcut::AddMarker => {
                let pos = self.project.playhead;
                self.project.add_marker(pos, None);
                self.set_status(format!(
                    "Marker added at {}",
                    format_timecode_full(pos, self.project.sample_rate)
                ));
            }
            QepShortcut::PrevMarker => {
                if !self.is_recording_active() {
                    if let Some(m) = self.project.prev_marker(self.project.playhead) {
                        self.project.playhead = m;
                        self.engine.send(TransportCommand::Seek(m));
                        self.timeline.ensure_visible(m, vp_w);
                    }
                }
            }
            QepShortcut::NextMarker => {
                if !self.is_recording_active() {
                    if let Some(m) = self.project.next_marker(self.project.playhead) {
                        self.project.playhead = m;
                        self.engine.send(TransportCommand::Seek(m));
                        self.timeline.ensure_visible(m, vp_w);
                    }
                }
            }

            // Tracks, Sync, Snap
            QepShortcut::SelectTrack(idx) => {
                if idx < self.project.tracks.len() {
                    self.project.select_only_track(idx);
                }
            }
            QepShortcut::ArmFocusedTrackToggle => {
                let t = self.project.focused_track;
                if t < self.project.tracks.len() {
                    self.project.tracks[t].arm = !self.project.tracks[t].arm;
                    let armed = self.project.tracks[t].arm;
                    self.engine.sync_routing(&self.project);
                    if let Some(err) = self.engine.last_error.take() {
                        self.set_status(format!("Audio warning: {}", err));
                    } else {
                        self.set_status(format!(
                            "Track {} {}",
                            t + 1,
                            if armed {
                                if self.project.tracks[t].input_loopback {
                                    "ARMED (Loopback record (stereo) — excludes TinyDAW)"
                                } else {
                                    "ARMED for recording"
                                }
                            } else {
                                "Disarmed"
                            }
                        ));
                    }
                }
            }
            QepShortcut::SyncAll => self.project.toggle_sync_all(),
            QepShortcut::SyncTrack(idx) => {
                if idx < self.project.tracks.len() {
                    self.project.tracks[idx].sync = !self.project.tracks[idx].sync;
                }
            }
            QepShortcut::MuteTrack => {
                let t = self.project.focused_track;
                if let Some(tr) = self.project.tracks.get_mut(t) {
                    tr.mute = !tr.mute;
                    let muted = tr.mute;
                    self.sync_graph();
                    self.set_status(if muted {
                        format!("Track {} MUTED ({}M)", t + 1, MOD_ALT)
                    } else {
                        format!("Track {} Unmuted ({}M)", t + 1, MOD_ALT)
                    });
                }
            }
            QepShortcut::SoloTrack => {
                let f = self.project.focused_track;
                if let Some(t) = self.project.tracks.get_mut(f) {
                    t.solo = !t.solo;
                    let soloed = t.solo;
                    self.sync_graph();
                    self.set_status(if soloed {
                        format!("Track {} SOLO ({}S)", f + 1, MOD_ALT)
                    } else {
                        format!("Track {} Solo Off ({}S)", f + 1, MOD_ALT)
                    });
                }
            }
            QepShortcut::SnapToggle => {
                self.project.snap_enabled = !self.project.snap_enabled;
                self.set_status(format!(
                    "Snap: {}",
                    if self.project.snap_enabled { "ON" } else { "OFF" }
                ));
            }

            // Editing & Volume Automation
            QepShortcut::Undo => {
                if self.project.undo() {
                    self.sync_graph();
                    self.set_status("Undo");
                }
            }
            QepShortcut::Redo => {
                if self.project.redo() {
                    self.sync_graph();
                    self.set_status("Redo");
                }
            }
            QepShortcut::Cut => {
                let lbl = self.project.selected_tracks_label();
                let multi = self.project.active_selected_tracks().len() > 1;
                if self.project.cut_selection() {
                    self.last_copy_was_auto = false;
                    self.sync_os_clipboard_marker = true;
                    self.sync_graph();
                    if multi {
                        self.set_status(format!("Cut selection on {} (with micro-crossfade)", lbl));
                    } else {
                        self.set_status("Cut selection (with micro-crossfade)");
                    }
                }
            }
            QepShortcut::Copy => {
                // If automation points are selected via Cmd/Ctrl+Drag marquee (or Cmd+Click),
                // copy those automation points for Right-Click -> Paste Automation or Cmd/Ctrl+V!
                let copied_auto = self.timeline.copy_selected_auto_points(&self.project);
                if copied_auto > 0 {
                    self.last_copy_was_auto = true;
                    self.sync_os_clipboard_marker = true;
                    self.set_status(format!(
                        "Copied {} automation point(s) — Right-click anywhere to Paste Automation",
                        copied_auto
                    ));
                } else {
                    let lbl = self.project.selected_tracks_label();
                    let multi = self.project.active_selected_tracks().len() > 1;
                    if self.project.copy_selection() {
                        self.last_copy_was_auto = false;
                        self.sync_os_clipboard_marker = true;
                        if multi {
                            self.set_status(format!("Copied selection ({})", lbl));
                        } else {
                            self.set_status("Copied selection");
                        }
                    }
                }
            }
            QepShortcut::Paste => {
                if self.last_copy_was_auto && !self.timeline.auto_clipboard.is_empty() {
                    let t = self.project.focused_track;
                    let pos = self.project.playhead;
                    let n = self.timeline.paste_auto_points(&mut self.project, t, pos);
                    if n > 0 {
                        self.sync_graph();
                        self.set_status(format!(
                            "Pasted {} automation point(s) on Track {} at {}",
                            n,
                            t + 1,
                            format_timecode_full(pos, self.project.sample_rate)
                        ));
                    }
                } else if self.project.paste_at_playhead() {
                    self.sync_graph();
                    self.set_status("Pasted at Playhead");
                }
            }
            QepShortcut::SplitClipAtPlayhead => {
                if self.is_recording_active() {
                    self.set_status("● Recording locked — press Space to stop");
                } else {
                    let n = self.project.split_clips_at_playhead();
                    if n > 0 {
                        self.sync_graph();
                        self.set_status(format!(
                            "Split {} clip(s) at Playhead ({})",
                            n,
                            format_timecode_full(self.project.playhead, self.project.sample_rate)
                        ));
                    } else {
                        self.set_status("No clip under Playhead to split (S)");
                    }
                }
            }
            QepShortcut::MuteSelectedClips => {
                self.timeline.sanitize_selected_clips(&self.project);
                let targets: Vec<(usize, u64)> = if !self.timeline.selected_clips.is_empty() {
                    self.timeline.selected_clips.clone()
                } else if let Some(sc) = self.timeline.selected_clip {
                    vec![sc]
                } else {
                    // Fallback: clip(s) under Playhead on selected track(s)
                    let ph = self.project.playhead;
                    let mut found = Vec::new();
                    for ti in self.project.active_selected_tracks() {
                        if let Some(c) = self.project.tracks[ti]
                            .clips
                            .iter()
                            .find(|c| ph >= c.timeline_start && ph < c.timeline_end())
                        {
                            found.push((ti, c.id));
                        }
                    }
                    found
                };
                if let Some(muted) = self.project.toggle_mute_clips(&targets) {
                    self.sync_graph();
                    self.set_status(if muted {
                        format!("Muted clip(s) ({}M)", MOD_PRIMARY)
                    } else {
                        format!("Unmuted clip(s) ({}M)", MOD_PRIMARY)
                    });
                } else {
                    self.set_status("Select a clip (or place Playhead on a clip) to Mute/Unmute");
                }
            }
            QepShortcut::RippleDelete => {
                // 1) If automation points were box-selected with Cmd/Ctrl+Drag, Backspace deletes them!
                let deleted_auto = self.timeline.delete_selected_auto_points(&mut self.project);
                if deleted_auto > 0 {
                    self.sync_graph();
                    self.set_status(format!(
                        "Deleted {} selected automation point(s)",
                        deleted_auto
                    ));
                } else if self.timeline.selected_clips.len() > 1 {
                    // 2) Synced deletion for Clip Groups or Alt/Option multi-selected clips across tracks!
                    let targets = std::mem::take(&mut self.timeline.selected_clips);
                    self.timeline.selected_clip = None;
                    let deleted = self.project.delete_clips_list(&targets);
                    if deleted > 0 {
                        self.sync_graph();
                        self.set_status(format!("Deleted {} grouped/selected clip(s)", deleted));
                    }
                } else {
                    let lbl = self.project.selected_tracks_label();
                    let multi = self.project.active_selected_tracks().len() > 1;
                    if self.project.ripple_delete_selection() {
                        self.sync_graph();
                        if multi {
                            self.set_status(format!(
                                "Deleted selection on {} (ripple + micro-crossfade)",
                                lbl
                            ));
                        } else {
                            self.set_status("Deleted selection (ripple + micro-crossfade)");
                        }
                    }
                }
            }
            QepShortcut::Erase => {
                let lbl = self.project.selected_tracks_label();
                let multi = self.project.active_selected_tracks().len() > 1;
                if self.project.erase_selection() {
                    self.sync_graph();
                    if multi {
                        self.set_status(format!("Erased selection on {} (replaced with silence)", lbl));
                    } else {
                        self.set_status("Erased selection (replaced with silence)");
                    }
                }
            }
            QepShortcut::CropBoth => {
                let lbl = self.project.selected_tracks_label();
                let multi = self.project.active_selected_tracks().len() > 1;
                if self.project.crop_both_selection() {
                    self.sync_graph();
                    if multi {
                        self.set_status(format!("Cropped {} to selection", lbl));
                    } else {
                        self.set_status("Cropped to selection");
                    }
                }
            }
            QepShortcut::SelectCurrentClip => {
                self.project.select_current_clip();
            }
            QepShortcut::SelectAllTrack => {
                self.timeline.selected_clips.clear();
                self.project.select_all_on_track();
            }
            QepShortcut::FadeIn => {
                if self.project.fade_in_selection() {
                    self.sync_graph();
                    self.set_status("Applied Fade In (I)");
                }
            }
            QepShortcut::FadeOut => {
                if self.project.fade_out_selection() {
                    self.sync_graph();
                    self.set_status("Applied Fade Out (O)");
                }
            }
            QepShortcut::NormalizeDialog => {
                self.show_normalize_dialog = !self.show_normalize_dialog;
            }
            QepShortcut::GainUp1Db => {
                if self.project.nudge_selection_db(1.0) {
                    self.sync_graph();
                    self.set_status("Selection Gain +1 dB");
                }
            }
            QepShortcut::GainDown1Db => {
                if self.project.nudge_selection_db(-1.0) {
                    self.sync_graph();
                    self.set_status("Selection Gain -1 dB");
                }
            }
            QepShortcut::InsertSilencePreset(idx) => {
                let secs = [0.2, 0.5, 1.0, 5.0, 10.0]
                    .get(idx as usize)
                    .copied()
                    .unwrap_or(1.0);
                self.project.insert_silence(secs);
                self.sync_graph();
                self.set_status(format!("Inserted {:.1}s silence at Playhead", secs));
            }

            // Project File (New Project preserves all clips currently in the Clip List!)
            QepShortcut::NewProject => {
                self.stop_all();
                let sr = self.project.sample_rate;
                let kept_clips = std::mem::take(&mut self.project.clip_list);
                let kept_sel = self.project.selected_clip_list_id;
                let kept_count = kept_clips.len();
                self.project = Project::new(sr);
                self.project.restore_clip_list(kept_clips, kept_sel);
                self.clip_list_ui.sanitize(&self.project);
                self.open_eq_track = None;
                self.open_comp_track = None;
                self.open_slm_track = None;
                self.open_lim_track = None;
                self.open_rvb_track = None;
                self.open_dly_track = None;
                self.open_clip_fx = None;
                self.timeline.selected_clip = None;
                self.timeline.selected_clips.clear();
                self.timeline.selected_auto_points = None;
                self.timeline.reset_track_heights();
                self.sync_graph();
                if kept_count > 0 {
                    self.set_status(format!(
                        "New project (kept {} clip(s) in Clip List)",
                        kept_count
                    ));
                } else {
                    self.set_status("New empty project (2 tracks, add up to 16)");
                }
            }
            QepShortcut::OpenProject => self.open_project_dialog(),
            QepShortcut::SaveProject => {
                let _ = self.save_project_dialog(false);
            }
        }
    }

    fn play_clip_list_item(&mut self, id: u64) {
        if self.is_recording_active() {
            self.set_status("● Recording locked — press Space to stop");
            return;
        }
        if let Some(item) = self.project.clip_list.iter().find(|c| c.id == id) {
            self.engine.send(TransportCommand::PlayClipPreview {
                buffer: item.buffer.clone(),
            });
        }
    }
}

impl eframe::App for ObaeApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(
            "obae_cliplist_backup",
            if self.cliplist_backup_enabled { "1" } else { "0" }.to_string(),
        );
        storage.set_string("obae_ui_scale", format!("{:.2}", self.ui_scale));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Wait briefly if a background autosave snapshot is wrapping up, then clear crash-recovery lock & cache
        // so normal exits NEVER show the Crash Recovery prompt on next launch!
        let wait_start = Instant::now();
        while self.autosave_in_flight.load(Ordering::Acquire)
            && wait_start.elapsed().as_millis() < 400
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        clear_recovery_artifacts();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if (ctx.zoom_factor() - self.ui_scale).abs() > 0.005 {
            ctx.set_zoom_factor(self.ui_scale);
        }
        #[cfg(target_os = "macos")]
        {
            static HOOK_QUIT: std::sync::Once = std::sync::Once::new();
            HOOK_QUIT.call_once(route_macos_quit_menu_to_window_close);
        }

        // Track live window position, size, and maximized state for Save Software Settings
        ctx.input(|i| {
            let vp = i.viewport();
            if let Some(r) = vp.outer_rect {
                self.last_window_pos = Some([r.min.x, r.min.y]);
            }
            if let Some(r) = vp.inner_rect {
                self.last_window_size = Some([r.width(), r.height()]);
            }
            if let Some(maxed) = vp.maximized {
                self.last_window_maximized = maxed;
            }
        });

        // Intercept window close / Quit when project has unsaved changes
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.project.modified && !self.allow_close_confirmed {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.show_exit_confirm_dialog = true;
            }
        }

        // Keep dynamic loop & selection bounds synced lock-free into the RT audio thread every frame!
        self.engine.shared.sync_live_loop(&self.project);

        // Outbound OS Drag-and-Drop from Clip List into external apps (Jutel QEP, Sound Forge,
        // Logic Pro, Explorer, Finder, etc.) the instant the user drags a clip outside the TinyDAW window!
        if let Some(drag_id) = self.timeline.dragging_clip_list_id {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            if drag_out::is_primary_drag_outside_window() {
                self.timeline.dragging_clip_list_id = None;
                let to_export: Vec<(String, Arc<AudioBuffer>)> =
                    if self.clip_list_ui.selected_ids.len() > 1
                        && self.clip_list_ui.is_selected(drag_id)
                    {
                        self.project
                            .clip_list
                            .iter()
                            .filter(|c| self.clip_list_ui.is_selected(c.id))
                            .map(|c| (c.name.clone(), c.buffer.clone()))
                            .collect()
                    } else {
                        self.project
                            .clip_list
                            .iter()
                            .find(|c| c.id == drag_id)
                            .map(|c| vec![(c.name.clone(), c.buffer.clone())])
                            .unwrap_or_default()
                    };
                if !to_export.is_empty() {
                    let count = to_export.len();
                    let first_name = to_export[0].0.clone();
                    match drag_out::stage_clips_for_external_drag(
                        &to_export,
                        self.export_options.wav_bit_depth,
                    ) {
                        Ok(paths) => {
                            if let Err(e) = drag_out::start_external_file_drag(&paths) {
                                self.set_status(format!("External drag error: {}", e));
                            } else if count == 1 {
                                self.set_status(format!(
                                    "Dragged '{}.wav' out to external app",
                                    first_name
                                ));
                            } else {
                                self.set_status(format!(
                                    "Dragged {} clips (.wav) out to external app",
                                    count
                                ));
                            }
                        }
                        Err(e) => {
                            self.set_status(format!("External drag export error: {}", e));
                        }
                    }
                }
            }
        }

        // 1. Poll real-time audio engine state & meters
        let status = self.engine.shared.get_status();
        let is_active = status != TransportStatus::Stopped;

        if matches!(
            status,
            TransportStatus::Playing
                | TransportStatus::RecordingPreRoll
                | TransportStatus::Recording
                | TransportStatus::Paused
        ) {
            self.project.playhead = self.engine.shared.get_playhead();
        }

        // Drain live recorded audio frames for ALL simultaneously armed tracks
        if let Some(ref mut rec) = self.active_rec {
            if self.engine.shared.recording_active.load(Ordering::Relaxed) {
                if !rec.punched_in {
                    rec.punched_in = true;
                    rec.start_sample = self
                        .engine
                        .shared
                        .record_start_sample
                        .load(Ordering::Relaxed);
                }
                for tr in &mut rec.tracks {
                    self.engine
                        .drain_recorded_track(tr.track_idx, &mut tr.raw_l, &mut tr.raw_r);
                    // Keep every recording track (hardware mic + loopback) tightly synchronized to
                    // the master Playhead even when macOS/VoIP briefly stalls or reconfigures a stream!
                    let expected = self.engine.shared.expected_rec_frames(tr.input_sr) as usize;
                    sync_recording_track_to_playhead(
                        &mut tr.raw_l,
                        &mut tr.raw_r,
                        expected,
                        tr.input_sr,
                        tr.flushed_samples,
                    );
                }
                // Incrementally spool live recorded PCM to `recovery/live_takes/` every ~2.5s
                // so even a crash mid-recording preserves the audio!
                if rec.last_flush.elapsed().as_secs_f32() >= 2.5 {
                    flush_active_recording_to_disk(rec);
                    rec.last_flush = Instant::now();
                }
            }
        }

        // Periodic zero-stutter background Crash Recovery autosave (skipped while actively dragging)
        if !ctx.input(|i| i.pointer.any_down()) {
            self.maybe_trigger_recovery_autosave(false);
        }

        // Poll active background render/export job (keeps UI 100% responsive on long audio files!)
        if let Some(ref job) = self.bg_job {
            match job.rx.try_recv() {
                Ok(BgJobResult::AddClipListItem {
                    buffer,
                    name,
                    status_msg,
                }) => {
                    if !buffer.is_empty() {
                        self.backup_cliplist_buffer_if_enabled(buffer.clone());
                        self.project.add_to_clip_list(buffer, Some(name), None);
                        self.autosave_dirty_seq = self.autosave_dirty_seq.wrapping_add(1);
                    }
                    self.bg_job = None;
                    self.set_status(status_msg);
                }
                Ok(BgJobResult::OpenExportDialog {
                    buffer,
                    default_name,
                }) => {
                    self.bg_job = None;
                    if buffer.is_empty() {
                        self.set_status("Nothing to export — tracks are empty");
                    } else {
                        self.set_status("Mixdown ready — choose export format");
                        self.open_export_dialog(buffer, default_name);
                    }
                }
                Ok(BgJobResult::ExportDone { status_msg }) => {
                    self.bg_job = None;
                    self.set_status(status_msg);
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.bg_job = None;
                }
            }
        }

        // Relaxed broadcast PPM ballistics & single unified IN/OUT mode switching:
        //  - Measures INPUT when recording or when a track is armed (and not purely playing back)
        //  - Measures OUTPUT otherwise
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_frame_instant)
            .as_secs_f32()
            .clamp(0.001, 0.1);
        self.last_frame_instant = now;

        let (ml, mr) = self.engine.shared.take_master_peaks();
        let any_armed = self.engine.shared.any_track_armed();
        let (il, ir) = if any_armed {
            self.engine.shared.take_input_peaks()
        } else {
            let _ = self.engine.shared.take_input_peaks();
            (0.0, 0.0)
        };

        let meter_mode = if status == TransportStatus::Recording
            || (any_armed
                && status != TransportStatus::Playing
                && status != TransportStatus::ClipPreview
                && status != TransportStatus::RecordingPreRoll)
        {
            MeterMode::Input
        } else {
            MeterMode::Output
        };

        let (raw_l, raw_r) = match meter_mode {
            MeterMode::Input => (il, ir),
            MeterMode::Output => (ml, mr),
        };
        self.meter_ballistics.update(raw_l, raw_r, meter_mode, dt);

        // Request smooth repaint during playback, recording, active meter decay, or active background job
        let meter_alive = self.meter_ballistics.bar_l_db > crate::model::MIN_DB + 0.5
            || self.meter_ballistics.bar_r_db > crate::model::MIN_DB + 0.5
            || self.meter_ballistics.hold_l_db > crate::model::MIN_DB + 0.5
            || self.meter_ballistics.hold_r_db > crate::model::MIN_DB + 0.5
            || self.meter_ballistics.led_db > crate::model::MIN_DB + 0.5;
        if is_active || meter_alive || self.bg_job.is_some() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }

        // 2. Collect and execute 1-to-1 QEP keyboard shortcuts (paused while exit or crash-recovery modal is open)
        if !self.show_exit_confirm_dialog && self.pending_recovery.is_none() {
            for sc in collect_shortcuts(ctx) {
                crate::crash_log::record_action(format!("Shortcut::{:?}", sc));
                self.handle_shortcut(sc);
            }
        } else if self.show_exit_confirm_dialog && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_exit_confirm_dialog = false;
        }

        // 3. Top Menu Bar
        egui::TopBottomPanel::top("qep_menu_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("New Project (Cmd+N)").clicked() {
                        self.handle_shortcut(QepShortcut::NewProject);
                        ui.close_menu();
                    }
                    if ui.button("Open Project... (Cmd+O)").clicked() {
                        self.open_project_dialog();
                        ui.close_menu();
                    }
                    if ui.button("Save Project (Cmd+S)").clicked() {
                        self.save_project_dialog(false);
                        ui.close_menu();
                    }
                    if ui.button("Save Project As...").clicked() {
                        self.save_project_dialog(true);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Import Audio to Focused Track...").clicked() {
                        self.open_audio_dialog(true);
                        ui.close_menu();
                    }
                    if ui.button("Import Audio to Clip List... (F11)").clicked() {
                        self.open_audio_dialog(false);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Export Mixdown (All Tracks) WAV / MP3...").clicked() {
                        self.export_mixdown_dialog();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .checkbox(&mut self.cliplist_backup_enabled, "Clip List Backup")
                        .on_hover_text(
                            "Auto-backup every clip exported to Clip List as fast 96 kbps MP3 in BACKUP/<d-m-y>/ next to TinyDAW",
                        )
                        .changed()
                    {
                        if self.cliplist_backup_enabled {
                            match ensure_cliplist_backup_dir() {
                                Ok(dir) => {
                                    self.set_status(format!(
                                        "Clip List Backup ON → {}",
                                        dir.display()
                                    ));
                                }
                                Err(e) => {
                                    self.cliplist_backup_enabled = false;
                                    self.set_status(format!("Clip List Backup error: {}", e));
                                }
                            }
                        } else {
                            self.set_status("Clip List Backup OFF");
                        }
                    }
                    ui.separator();
                    if ui
                        .button("Save Software Settings...")
                        .on_hover_text("Save all TinyDAW software preferences (audio devices, X-Fade, UI scale, view & export options — no projects or audio files)")
                        .clicked()
                    {
                        self.save_software_settings_dialog();
                        ui.close_menu();
                    }
                    if ui
                        .button("Load Software Settings...")
                        .on_hover_text("Load saved TinyDAW software preferences from a .json file")
                        .clicked()
                    {
                        self.load_software_settings_dialog(ctx);
                        ui.close_menu();
                    }
                });

                ui.menu_button("Edit", |ui| {
                    if ui
                        .add_enabled(self.project.can_undo(), egui::Button::new("Undo (Cmd+Z)"))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::Undo);
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(
                            self.project.can_redo(),
                            egui::Button::new("Redo (Shift+Cmd+Z)"),
                        )
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::Redo);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Cut (Cmd+X)").clicked() {
                        self.handle_shortcut(QepShortcut::Cut);
                        ui.close_menu();
                    }
                    if ui.button("Copy (Cmd+C)").clicked() {
                        self.handle_shortcut(QepShortcut::Copy);
                        ui.close_menu();
                    }
                    if ui.button("Paste at Playhead (Cmd+V)").clicked() {
                        self.handle_shortcut(QepShortcut::Paste);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Split Clip at Playhead (S)").clicked() {
                        self.handle_shortcut(QepShortcut::SplitClipAtPlayhead);
                        ui.close_menu();
                    }
                    if ui
                        .button(format!(
                            "Delete Selection / Ripple ({} / {}{})",
                            KEY_DEL, MOD_PRIMARY, KEY_DEL
                        ))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::RippleDelete);
                        ui.close_menu();
                    }
                    if ui
                        .button(format!("Erase Selection / Silence ({}E)", MOD_PRIMARY))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::Erase);
                        ui.close_menu();
                    }
                    if ui
                        .button(format!("Crop Both ({}T)", MOD_PRIMARY))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::CropBoth);
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Insert Silence at Playhead", |ui| {
                        for (idx, (lbl, secs)) in [
                            ("0.2 seconds", 0.2),
                            ("0.5 seconds", 0.5),
                            ("1.0 second ", 1.0),
                            ("5.0 seconds", 5.0),
                            ("10.0 seconds", 10.0),
                        ]
                        .iter()
                        .enumerate()
                        {
                            if ui
                                .button(format!("{} ({}{})", lbl, MOD_PRIMARY, idx + 1))
                                .clicked()
                            {
                                self.project.insert_silence(*secs);
                                self.sync_graph();
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    if ui
                        .button(format!("Gain +1 dB on Selection (+ / {}↑)", MOD_PRIMARY))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::GainUp1Db);
                        ui.close_menu();
                    }
                    if ui
                        .button(format!("Gain -1 dB on Selection (- / {}↓)", MOD_PRIMARY))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::GainDown1Db);
                        ui.close_menu();
                    }
                    if ui.button("Fade In (I)").clicked() {
                        self.handle_shortcut(QepShortcut::FadeIn);
                        ui.close_menu();
                    }
                    if ui.button("Fade Out (O)").clicked() {
                        self.handle_shortcut(QepShortcut::FadeOut);
                        ui.close_menu();
                    }
                    if ui.button("Normalize Selection / Track...").clicked() {
                        self.show_normalize_dialog = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Make Track Mono to Clip List", |ui| {
                        let t = self.project.focused_track;
                        for src in [MonoSource::Left, MonoSource::Right, MonoSource::Both] {
                            if ui.button(src.label()).clicked() {
                                self.start_bg_make_track_mono(t, src);
                                ui.close_menu();
                            }
                        }
                    });
                });

                ui.menu_button("Track", |ui| {
                    let count = self.project.track_count();
                    if ui.button("Select All Tracks").clicked() {
                        self.project.select_all_tracks();
                        self.set_status(format!(
                            "Selected all tracks ({}) — press F9 to sum selection to Clip List",
                            self.project.selected_tracks_label()
                        ));
                        ui.close_menu();
                    }
                    let sel_count = self.project.active_selected_tracks().len();
                    let has_sel = self.project.selection_range().is_some();
                    let sum_lbl = if sel_count > 1 {
                        format!(
                            "Sum Selection ({}) → Clip List (F9)",
                            self.project.selected_tracks_label()
                        )
                    } else {
                        "Copy Selection → Clip List (F9)".to_string()
                    };
                    if ui
                        .add_enabled(has_sel, egui::Button::new(sum_lbl))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::CopySelectionToClipList);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            count < MAX_TRACKS,
                            egui::Button::new(format!("Add Track ({}/{})", count, MAX_TRACKS)),
                        )
                        .clicked()
                    {
                        if self.add_track_with_prefs().is_some() {
                            self.timeline.focus_new_track_view();
                            self.sync_graph();
                            self.set_status(format!(
                                "Added Track {} ({}/{})",
                                self.project.track_count(),
                                self.project.track_count(),
                                MAX_TRACKS
                            ));
                        }
                        ui.close_menu();
                    }
                    let sel_count = self.project.active_selected_tracks().len();
                    let rm_lbl = if sel_count > 1 {
                        format!(
                            "Remove {} Selected Tracks ({})",
                            sel_count,
                            self.project.selected_tracks_label()
                        )
                    } else {
                        format!("Remove Focused Track (T{})", self.project.focused_track + 1)
                    };
                    if ui
                        .add_enabled(count > 1, egui::Button::new(rm_lbl))
                        .clicked()
                    {
                        let removed = self.project.remove_selected_tracks();
                        if removed > 0 {
                            self.open_eq_track = None;
                            self.open_comp_track = None;
                            self.open_slm_track = None;
                            self.open_lim_track = None;
                            self.open_rvb_track = None;
                            self.open_dly_track = None;
                            self.open_clip_fx = None;
                            self.timeline.reset_track_heights();
                            self.sync_graph();
                            self.set_status(format!(
                                "Removed {} track(s) ({} remaining)",
                                removed,
                                self.project.track_count()
                            ));
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Reset Track Heights (Fit Window)").clicked() {
                        self.timeline.reset_track_heights();
                        ui.close_menu();
                    }
                    if ui.button("4-Band EQ (Focused Track)...").clicked() {
                        self.open_eq_track = Some(self.project.focused_track);
                        ui.close_menu();
                    }
                    if ui.button("One-Knob Comp 1:2.4 (Focused Track)...").clicked() {
                        self.open_comp_track = Some(self.project.focused_track);
                        ui.close_menu();
                    }
                    if ui.button("Soft Limiter / Field Rescue (SLM)...").clicked() {
                        let t = self.project.focused_track;
                        if t < self.project.tracks.len() && !self.project.tracks[t].slm.enabled {
                            self.project.tracks[t].slm.enabled = true;
                            self.sync_graph();
                        }
                        self.open_slm_track = Some(t);
                        ui.close_menu();
                    }
                    if ui.button("Brickwall Limiter (LIM, Focused Track)...").clicked() {
                        self.open_lim_track = Some(self.project.focused_track);
                        ui.close_menu();
                    }
                    if ui.button("Stereo Reverb (RVB)...").clicked() {
                        self.open_rvb_track = Some(self.project.focused_track);
                        ui.close_menu();
                    }
                    if ui.button("Stereo Delay (DLY)...").clicked() {
                        self.open_dly_track = Some(self.project.focused_track);
                        ui.close_menu();
                    }
                    if ui
                        .button(format!("Arm / Disarm Focused Track ({}R)", MOD_ALT))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::ArmFocusedTrackToggle);
                        ui.close_menu();
                    }
                    if ui
                        .button(format!("Mute Focused Track ({}M)", MOD_ALT))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::MuteTrack);
                        ui.close_menu();
                    }
                    if ui
                        .button(format!("Solo Focused Track ({}S)", MOD_ALT))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::SoloTrack);
                        ui.close_menu();
                    }
                    if ui.button("Sync All Tracks (Shift+0)").clicked() {
                        self.project.toggle_sync_all();
                        ui.close_menu();
                    }
                });

                ui.menu_button("Control", |ui| {
                    if ui.button("Play / Stop / Roll Armed Rec (Space)").clicked() {
                        self.play_stop_or_roll_record();
                        ui.close_menu();
                    }
                    if ui
                        .button(format!("Return Playhead: Start ↔ 00:00 ({})", KEY_ENTER))
                        .clicked()
                    {
                        self.enter_return_toggle();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Arm Record (R, then Space)").clicked() {
                        self.toggle_arm_record(false);
                        ui.close_menu();
                    }
                    if ui.button("Arm Record from Next Marker (T, then Space)").clicked() {
                        self.toggle_arm_record(true);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .button(format!("Go to Time... ({}G)", MOD_PRIMARY))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::GoToTime);
                        ui.close_menu();
                    }
                });

                ui.menu_button("Audio / Session", |ui| {
                    if ui.button("Audio Devices & Drivers (CoreAudio/WASAPI)...").clicked() {
                        self.output_devices = AudioEngine::list_output_devices();
                        self.input_devices = AudioEngine::list_input_devices();
                        self.show_audio_settings = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.label("Session Sample Rate:");
                    for &sr in &[44100_u32, 48000, 96000] {
                        if ui
                            .selectable_label(self.project.sample_rate == sr, format!("{} Hz", sr))
                            .clicked()
                        {
                            self.project.sample_rate = sr;
                            self.sync_graph();
                            self.set_status(format!(
                                "Session sample rate set to {} Hz (new imports will auto-convert)",
                                sr
                            ));
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui
                        .checkbox(
                            &mut self.project.auto_overlap_xfade,
                            "X-Fade: Auto-Match Overlap Length",
                        )
                        .on_hover_text(
                            "Automatically sets clip crossfade duration to the exact overlap length when clips overlap on the same track",
                        )
                        .changed()
                    {
                        self.project.recompute_all_overlap_crossfades();
                        self.sync_graph();
                        self.set_status(if self.project.auto_overlap_xfade {
                            "X-Fade set to Auto-Match Clip Overlap Length".to_string()
                        } else {
                            format!(
                                "X-Fade set to fixed max {:.0} ms",
                                self.project.micro_crossfade_ms
                            )
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Ripple / Fixed X-Fade (ms):");
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.project.micro_crossfade_ms)
                                    .range(0.0..=2000.0)
                                    .speed(1.0),
                            )
                            .changed()
                        {
                            if !self.project.auto_overlap_xfade {
                                self.project.recompute_all_overlap_crossfades();
                                self.sync_graph();
                            }
                        }
                    });
                });

                ui.menu_button("View", |ui| {
                    ui.checkbox(&mut self.show_clip_list, "Show Clip List");
                    ui.checkbox(&mut self.timeline.show_stereo_out, "Show STEREO OUT Strip");
                    ui.add_enabled(
                        self.timeline.show_stereo_out,
                        egui::Checkbox::new(
                            &mut self.timeline.stereo_out_minimized,
                            "Minimize STEREO OUT (Single Row)",
                        ),
                    );
                    ui.checkbox(&mut self.timeline.show_automation, "Show Volume Automation");
                    let mut follow = self.timeline.follow_playhead;
                    if ui.checkbox(&mut follow, "Follow Playhead (`)").changed() {
                        self.toggle_follow_playhead();
                    }
                    ui.separator();
                    ui.menu_button(
                        format!("UI Scale / Low Vision ({:.0}%)", self.ui_scale * 100.0),
                        |ui| {
                            for &(scale, label) in &[
                                (1.00_f32, "100% — Normal (Default)"),
                                (1.15_f32, "115% — Comfortable"),
                                (1.25_f32, "125% — Large (Low Vision — Recommended)"),
                                (1.40_f32, "140% — Extra Large (High Visibility)"),
                                (1.50_f32, "150% — Maximum"),
                            ] {
                                let selected = (self.ui_scale - scale).abs() < 0.02;
                                if ui.selectable_label(selected, label).clicked() {
                                    self.ui_scale = scale;
                                    ctx.set_zoom_factor(scale);
                                    self.set_status(format!(
                                        "UI Scale set to {:.0}% (saved automatically)",
                                        scale * 100.0
                                    ));
                                    ui.close_menu();
                                }
                            }
                        },
                    );
                });

                ui.menu_button("Help", |ui| {
                    if ui.button("TinyDAW User Guide...").clicked() {
                        self.show_user_guide = true;
                        ui.close_menu();
                    }
                    if ui.button("TinyDAW Keyboard Shortcuts (F1)").clicked() {
                        self.show_shortcuts_dialog = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    let log_cnt = crate::crash_log::count_crash_logs();
                    let logs_lbl = if log_cnt > 0 {
                        format!("Open Crash Logs Folder ({})", log_cnt)
                    } else {
                        "Open Crash Logs Folder".to_string()
                    };
                    if ui
                        .button(logs_lbl)
                        .on_hover_text("Open the folder where TinyDAW automatically saves crash reports & backtraces")
                        .clicked()
                    {
                        match crate::crash_log::open_logs_folder() {
                            Ok(dir) => {
                                self.set_status(format!("Opened Crash Logs folder: {}", dir.display()));
                            }
                            Err(e) => {
                                self.set_status(format!("Crash Logs folder error: {}", e));
                            }
                        }
                        ui.close_menu();
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::Frame::none()
                        .fill(Color32::from_rgb(38, 52, 72))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(72, 108, 150)))
                        .rounding(Rounding::same(3.0))
                        .inner_margin(egui::Margin::symmetric(6.0, 1.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(concat!("TinyDAW ", env!("CARGO_PKG_VERSION")))
                                    .font(FontId::monospace(9.5))
                                    .color(Color32::from_rgb(155, 215, 255))
                                    .strong(),
                            );
                        });
                    ui.add_space(6.0);
                    // One-click Low-Vision UI Scale dropdown right in the top bar!
                    let scale_active = self.ui_scale > 1.02;
                    let scale_txt = RichText::new(format!("Aa {:.0}%", self.ui_scale * 100.0))
                        .font(FontId::monospace(10.0))
                        .color(if scale_active {
                            Color32::from_rgb(255, 232, 115)
                        } else {
                            Color32::from_rgb(205, 218, 236)
                        })
                        .strong();
                    ui.menu_button(scale_txt, |ui| {
                        ui.label(
                            RichText::new("UI Scale (Accessibility / Low Vision)")
                                .size(11.0)
                                .color(Color32::from_rgb(150, 195, 245))
                                .strong(),
                        );
                        ui.separator();
                        for &(scale, label) in &[
                            (1.00_f32, "100% — Normal"),
                            (1.15_f32, "115% — Comfortable"),
                            (1.25_f32, "125% — Large (Recommended)"),
                            (1.40_f32, "140% — Extra Large"),
                            (1.50_f32, "150% — Maximum"),
                        ] {
                            let selected = (self.ui_scale - scale).abs() < 0.02;
                            if ui.selectable_label(selected, label).clicked() {
                                self.ui_scale = scale;
                                ctx.set_zoom_factor(scale);
                                self.set_status(format!(
                                    "UI Scale set to {:.0}% (saved automatically)",
                                    scale * 100.0
                                ));
                                ui.close_menu();
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "{}{}  •  {} Hz",
                            self.project.name,
                            if self.project.modified { "*" } else { "" },
                            self.project.sample_rate
                        ))
                        .font(FontId::monospace(11.0))
                        .color(Color32::from_rgb(205, 216, 232)),
                    );
                });
            });
        });

        // 4. Top Control Deck (full window width — leaves upper-right space open for future buttons)
        egui::TopBottomPanel::top("qep_control_deck")
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(28, 33, 43))
                    .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                    .stroke(Stroke::new(1.2_f32, Color32::from_rgb(58, 69, 88))),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Left: Clocks Cluster (Yellow Start, Green Len, Red End, Big Playhead + Arm/Status Badge)
                    draw_qep_clocks(
                        ui,
                        self.project.playhead,
                        self.project.sel_start,
                        self.project.sel_end,
                        self.project.sample_rate,
                        status,
                        self.rec_arm,
                    );

                    ui.add_space(8.0);

                    // Right of Clocks: Row 1 (Transport, Arm Rec R/T, Record Mode, Markers) & Row 2 (Edit & Zoom)
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;

                            if ui
                                .button("⏮")
                                .on_hover_text(format!(
                                    "Return Playhead: Start ↔ 00:00 ({})",
                                    KEY_ENTER
                                ))
                                .clicked()
                            {
                                self.enter_return_toggle();
                            }
                            if ui.button("◀◀").on_hover_text("Rewind 5x").clicked() {
                                self.handle_shortcut(QepShortcut::Rewind);
                            }
                            let play_fill = if status == TransportStatus::Playing {
                                Color32::from_rgb(30, 125, 65)
                            } else if self.rec_arm != RecArmState::Off {
                                Color32::from_rgb(175, 45, 35)
                            } else {
                                Color32::from_rgb(38, 44, 54)
                            };
                            let play_lbl = match self.rec_arm {
                                RecArmState::Off => "▶ Play",
                                RecArmState::ArmedNormal => "▶ ROLL REC",
                                RecArmState::ArmedFromMarker => "▶ ROLL M-REC",
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(play_lbl).color(Color32::WHITE).strong(),
                                    )
                                    .fill(play_fill),
                                )
                                .on_hover_text("Play / Stop / Roll Armed Recording (Space)")
                                .clicked()
                            {
                                self.play_stop_or_roll_record();
                            }
                            if ui.button("⏸").on_hover_text("Pause (P)").clicked() {
                                self.handle_shortcut(QepShortcut::Pause);
                            }
                            if ui.button("■ Stop").on_hover_text("Stop / Disarm").clicked() {
                                self.stop_all();
                            }
                            if ui.button("▶▶").on_hover_text("Fast Forward 5x").clicked() {
                                self.handle_shortcut(QepShortcut::Forward);
                            }

                            ui.separator();

                            // Arm Record (R) & Arm Record from Marker (T) — then press Space to roll!
                            let rec_armed = self.rec_arm == RecArmState::ArmedNormal
                                || status == TransportStatus::Recording;
                            let rec_fill = if rec_armed {
                                Color32::from_rgb(205, 35, 35)
                            } else {
                                Color32::from_rgb(78, 28, 30)
                            };
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("● ARM REC (R)").color(Color32::WHITE).strong())
                                        .fill(rec_fill),
                                )
                                .on_hover_text("Arm Record at Playhead (R), then press Space to record")
                                .clicked()
                            {
                                self.toggle_arm_record(false);
                            }

                            let mrec_armed = self.rec_arm == RecArmState::ArmedFromMarker
                                || status == TransportStatus::RecordingPreRoll;
                            let mrec_fill = if mrec_armed {
                                Color32::from_rgb(205, 95, 22)
                            } else {
                                Color32::from_rgb(95, 45, 22)
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("● ARM MARKER (T)").color(Color32::WHITE).strong(),
                                    )
                                    .fill(mrec_fill),
                                )
                                .on_hover_text("Arm Record from Next Marker (T), then press Space for pre-roll punch-in")
                                .clicked()
                            {
                                self.toggle_arm_record(true);
                            }

                            // Record Mode Toggle: Overwrite vs Insert (explicit high-contrast fills)
                            let ov_sel = self.project.record_mode == RecordMode::Overwrite;
                            let ov_btn = egui::Button::new(
                                RichText::new("OVERWRITE")
                                    .color(if ov_sel {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(205, 215, 230)
                                    })
                                    .strong(),
                            )
                            .fill(if ov_sel {
                                Color32::from_rgb(36, 108, 185)
                            } else {
                                Color32::from_rgb(41, 48, 61)
                            });
                            if ui
                                .add(ov_btn)
                                .on_hover_text("Record Overwrite Mode")
                                .clicked()
                            {
                                self.project.record_mode = RecordMode::Overwrite;
                            }
                            let ins_btn = egui::Button::new(
                                RichText::new("INSERT")
                                    .color(if !ov_sel {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(205, 215, 230)
                                    })
                                    .strong(),
                            )
                            .fill(if !ov_sel {
                                Color32::from_rgb(36, 108, 185)
                            } else {
                                Color32::from_rgb(41, 48, 61)
                            });
                            if ui
                                .add(ins_btn)
                                .on_hover_text("Record Insert Mode (pushes audio right)")
                                .clicked()
                            {
                                self.project.record_mode = RecordMode::Insert;
                            }

                            ui.separator();

                            // Live Markers
                            if ui.button("⚑ +Marker (M)").on_hover_text("Drop Marker live (M)").clicked() {
                                self.handle_shortcut(QepShortcut::AddMarker);
                            }
                            if ui.button("◀M (J)").on_hover_text("Previous Marker (J)").clicked() {
                                self.handle_shortcut(QepShortcut::PrevMarker);
                            }
                            if ui.button("M▶ (K)").on_hover_text("Next Marker (K)").clicked() {
                                self.handle_shortcut(QepShortcut::NextMarker);
                            }
                        });

                        ui.add_space(5.0);

                        // Row 2: Quick Edit, Automation (+/-1dB, I/O), Sync All, Snap, Zoom
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;

                            if ui
                                .small_button("✂ Ripple Del")
                                .on_hover_text(format!(
                                    "Delete Selection with micro-crossfade ({} / {}{})",
                                    KEY_DEL, MOD_PRIMARY, KEY_DEL
                                ))
                                .clicked()
                            {
                                self.handle_shortcut(QepShortcut::RippleDelete);
                            }
                            if ui
                                .small_button("Erase")
                                .on_hover_text(format!(
                                    "Erase to Silence without shifting ({}E)",
                                    MOD_PRIMARY
                                ))
                                .clicked()
                            {
                                self.handle_shortcut(QepShortcut::Erase);
                            }
                            if ui
                                .small_button("Crop")
                                .on_hover_text(format!("Crop Both ({}T)", MOD_PRIMARY))
                                .clicked()
                            {
                                self.handle_shortcut(QepShortcut::CropBoth);
                            }
                            if ui
                                .small_button("-1dB")
                                .on_hover_text(format!(
                                    "Lower selection by 1 dB (- / {}↓)",
                                    MOD_PRIMARY
                                ))
                                .clicked()
                            {
                                self.handle_shortcut(QepShortcut::GainDown1Db);
                            }
                            if ui
                                .small_button("+1dB")
                                .on_hover_text(format!(
                                    "Raise selection by 1 dB (+ / {}↑)",
                                    MOD_PRIMARY
                                ))
                                .clicked()
                            {
                                self.handle_shortcut(QepShortcut::GainUp1Db);
                            }
                            if ui.small_button("Fade In (I)").clicked() {
                                self.handle_shortcut(QepShortcut::FadeIn);
                            }
                            if ui.small_button("Fade Out (O)").clicked() {
                                self.handle_shortcut(QepShortcut::FadeOut);
                            }
                            if ui.small_button("Norm").on_hover_text("Peak Normalize Selection/Track (Q)").clicked() {
                                self.show_normalize_dialog = true;
                            }

                            ui.separator();

                            let snap_on = self.project.snap_enabled;
                            let snap_btn = egui::Button::new(
                                RichText::new("SNAP (F8)")
                                    .color(if snap_on {
                                        Color32::BLACK
                                    } else {
                                        Color32::from_rgb(232, 238, 248)
                                    })
                                    .strong(),
                            )
                            .small()
                            .fill(if snap_on {
                                Color32::from_rgb(70, 185, 245)
                            } else {
                                Color32::from_rgb(41, 48, 61)
                            });
                            if ui
                                .add(snap_btn)
                                .on_hover_text(format!("Snap On/Off (F8 / {}K)", MOD_PRIMARY))
                                .clicked()
                            {
                                self.handle_shortcut(QepShortcut::SnapToggle);
                            }

                            let all_sync = self.project.tracks.iter().all(|t| t.sync);
                            let sync_btn = egui::Button::new(
                                RichText::new("SYNC ALL")
                                    .color(if all_sync {
                                        Color32::BLACK
                                    } else {
                                        Color32::from_rgb(232, 238, 248)
                                    })
                                    .strong(),
                            )
                            .small()
                            .fill(if all_sync {
                                Color32::from_rgb(70, 185, 245)
                            } else {
                                Color32::from_rgb(41, 48, 61)
                            });
                            if ui.add(sync_btn).on_hover_text("Sync All Tracks (Shift+0)").clicked() {
                                self.project.toggle_sync_all();
                            }

                            let follow_on = self.timeline.follow_playhead;
                            let follow_btn = egui::Button::new(
                                RichText::new("▶| FOLLOW (`)")
                                    .color(if follow_on {
                                        Color32::BLACK
                                    } else {
                                        Color32::from_rgb(232, 238, 248)
                                    })
                                    .strong(),
                            )
                            .small()
                            .fill(if follow_on {
                                Color32::from_rgb(52, 200, 145)
                            } else {
                                Color32::from_rgb(41, 48, 61)
                            });
                            if ui
                                .add(follow_btn)
                                .on_hover_text(
                                    "Follow Playhead (`) — smoothly rolls timeline with playhead; scrolling manually pauses follow",
                                )
                                .clicked()
                            {
                                self.toggle_follow_playhead();
                            }

                            ui.separator();

                            let vp_w = self.timeline.last_tracks_rect.width().max(800.0);
                            if ui.small_button("Z+").on_hover_text("Zoom In (↑)").clicked() {
                                self.timeline.zoom_around(self.project.playhead, 0.55, vp_w);
                            }
                            if ui.small_button("Z-").on_hover_text("Zoom Out (↓)").clicked() {
                                self.timeline.zoom_around(self.project.playhead, 1.8, vp_w);
                            }
                            if ui.small_button("Z Sel").on_hover_text("Zoom to Selection").clicked() {
                                if let Some((s, e)) = self.project.selection_range() {
                                    self.timeline.zoom_to_selection(s, e, vp_w);
                                }
                            }
                            if ui.small_button("Z All").on_hover_text("Zoom Full Out").clicked() {
                                self.timeline
                                    .zoom_full_out(self.project.total_length(), vp_w);
                            }

                            let vz_lbl = format!("Wave {}x", self.timeline.vertical_zoom as i32);
                            if ui
                                .small_button(vz_lbl)
                                .on_hover_text("Visual waveform zoom (Shortcut: X toggles 1x/2x; click cycles 1x / 2x / 4x — does not change audio volume)")
                                .clicked()
                            {
                                self.timeline.vertical_zoom = match self.timeline.vertical_zoom as i32 {
                                    1 => 2.0,
                                    2 => 4.0,
                                    _ => 1.0,
                                };
                            }

                            ui.separator();

                            let tc = self.project.track_count();
                            if ui
                                .add_enabled(
                                    tc < MAX_TRACKS,
                                    egui::Button::new(
                                        RichText::new(format!("+ Track ({}/{})", tc, MAX_TRACKS))
                                            .color(Color32::from_rgb(236, 252, 242))
                                            .strong(),
                                    )
                                    .small()
                                    .fill(Color32::from_rgb(32, 92, 58)),
                                )
                                .on_hover_text("Add a new track (default 2, max 16)")
                                .clicked()
                            {
                                if self.add_track_with_prefs().is_some() {
                                    self.timeline.focus_new_track_view();
                                    self.sync_graph();
                                    self.set_status(format!(
                                        "Added Track {} ({}/{})",
                                        self.project.track_count(),
                                        self.project.track_count(),
                                        MAX_TRACKS
                                    ));
                                }
                            }
                            let sel_tc = self.project.active_selected_tracks().len();
                            let rm_btn_lbl = if sel_tc > 1 {
                                format!("- {} Tracks", sel_tc)
                            } else {
                                "- Track".to_string()
                            };
                            if ui
                                .add_enabled(tc > 1, egui::Button::new(rm_btn_lbl).small())
                                .on_hover_text("Remove selected track(s) (min 1 track kept)")
                                .clicked()
                            {
                                let removed = self.project.remove_selected_tracks();
                                if removed > 0 {
                                    self.open_eq_track = None;
                                    self.open_comp_track = None;
                                    self.open_slm_track = None;
                                    self.open_lim_track = None;
                                    self.open_rvb_track = None;
                                    self.open_dly_track = None;
                                    self.open_clip_fx = None;
                                    self.timeline.reset_track_heights();
                                    self.sync_graph();
                                    self.set_status(format!(
                                        "Removed {} track(s) ({} remaining)",
                                        removed,
                                        self.project.track_count()
                                    ));
                                }
                            }
                        });
                    });
                });
            });

        // 5. Bottom Status Bar (full window width, with centered live progress bar during exports/renders!)
        egui::TopBottomPanel::bottom("qep_status_bar")
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(21, 25, 33))
                    .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 66, 84))),
            )
            .show(ctx, |ui| {
                let bar_rect = ui.max_rect();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&self.status_message)
                            .font(FontId::monospace(11.0))
                            .color(Color32::from_rgb(218, 227, 240)),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let sel_tracks = self.project.active_selected_tracks();
                        let sel_info = if sel_tracks.len() > 1 {
                            format!("Selected: {}", self.project.selected_tracks_label())
                        } else {
                            format!("Focus: Track {}", self.project.focused_track + 1)
                        };
                        let xfade_lbl = if self.project.auto_overlap_xfade {
                            format!("Overlap ({:.0}ms)", self.project.micro_crossfade_ms)
                        } else {
                            format!("{:.0}ms", self.project.micro_crossfade_ms)
                        };
                        ui.label(
                            RichText::new(format!(
                                "{}  |  RecMode: {:?}  |  XFade: {}  |  Total: {}",
                                sel_info,
                                self.project.record_mode,
                                xfade_lbl,
                                format_timecode_full(
                                    self.project.content_end(),
                                    self.project.sample_rate
                                )
                            ))
                            .font(FontId::monospace(10.5))
                            .color(Color32::from_rgb(165, 182, 205)),
                        );
                    });
                });

                // Centered Progress Bar right in the middle of the bottom status bar!
                if let Some(ref job) = self.bg_job {
                    let frac = (job.progress.load(Ordering::Relaxed) as f32 / 1000.0).clamp(0.0, 1.0);
                    let pct = (frac * 100.0).round() as u32;
                    let pb_w = 270.0_f32.min((bar_rect.width() * 0.32).max(150.0));
                    let pb_h = 16.0_f32;
                    let center = bar_rect.center();
                    let pb_rect = Rect::from_center_size(center, Vec2::new(pb_w, pb_h));
                    let p = ui.painter();

                    // Recessed obsidian track
                    p.rect_filled(pb_rect, Rounding::same(3.5), Color32::from_rgb(10, 13, 19));
                    // Glowing emerald-cyan fill
                    if frac > 0.005 {
                        let fill_rect = Rect::from_min_max(
                            pb_rect.min,
                            Pos2::new(pb_rect.left() + pb_rect.width() * frac, pb_rect.bottom()),
                        );
                        p.rect_filled(fill_rect, Rounding::same(3.5), Color32::from_rgb(42, 182, 128));
                    }
                    p.rect_stroke(
                        pb_rect,
                        Rounding::same(3.5),
                        Stroke::new(1.0_f32, Color32::from_rgb(76, 130, 155)),
                    );
                    p.text(
                        pb_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{}  {}%", job.label, pct),
                        FontId::monospace(9.5),
                        Color32::WHITE,
                    );
                }
            });

        // 6. Right Docked Clip List Panel (aligned below Control Deck, matching tracks zone)
        let mut clip_list_rect = egui::Rect::NOTHING;
        if self.show_clip_list {
            let panel_resp = egui::SidePanel::right("qep_clip_list")
                .default_width(250.0)
                .min_width(200.0)
                .max_width(380.0)
                .frame(
                    egui::Frame::none()
                        .fill(Color32::from_rgb(27, 32, 42))
                        .inner_margin(egui::Margin::same(9.0))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(58, 69, 88))),
                )
                .show(ctx, |ui| {
                    draw_clip_list_panel(
                        ui,
                        &mut self.project,
                        &mut self.clip_list_ui,
                        status == TransportStatus::ClipPreview,
                    )
                });
            clip_list_rect = panel_resp.response.rect;

            for act in panel_resp.inner {
                match act {
                    ClipListAction::OpenFileToClipList => self.open_audio_dialog(false),
                    ClipListAction::SaveSelectedClip(id) => {
                        if let Some(it) = self.project.clip_list.iter().find(|c| c.id == id).cloned()
                        {
                            self.open_export_dialog(it.buffer, it.name);
                        }
                    }
                    ClipListAction::BulkExportClips(ids) => {
                        let items: Vec<(Arc<AudioBuffer>, String)> = ids
                            .into_iter()
                            .filter_map(|id| {
                                self.project
                                    .clip_list
                                    .iter()
                                    .find(|c| c.id == id)
                                    .map(|c| (c.buffer.clone(), c.name.clone()))
                            })
                            .collect();
                        self.open_bulk_export_dialog(items);
                    }
                    ClipListAction::PlayClip(id) => self.play_clip_list_item(id),
                    ClipListAction::StopClipPreview => self.stop_all(),
                    ClipListAction::InsertClipOnFocusedTrack(id) => {
                        if let Some(it) = self.project.clip_list.iter().find(|c| c.id == id).cloned()
                        {
                            let t = self.project.focused_track;
                            let pos = self.project.playhead;
                            self.project
                                .insert_buffer_on_track(t, pos, it.buffer, it.name.clone());
                            self.sync_graph();
                            self.set_status(format!(
                                "Inserted '{}' on Track {}",
                                it.name,
                                t + 1
                            ));
                        }
                    }
                    ClipListAction::InsertClipAtTrackBeginning(id) => {
                        if let Some(it) = self.project.clip_list.iter().find(|c| c.id == id).cloned()
                        {
                            let t = self.project.focused_track;
                            self.project
                                .insert_buffer_on_track(t, 0, it.buffer, it.name.clone());
                            self.sync_graph();
                            self.set_status(format!(
                                "Inserted '{}' at Track {} beginning (00:00:00.00)",
                                it.name,
                                t + 1
                            ));
                        }
                    }
                    ClipListAction::AppendClipToFocusedTrack(id) => {
                        if let Some(it) = self.project.clip_list.iter().find(|c| c.id == id).cloned()
                        {
                            let t = self.project.focused_track;
                            let pos = self.project.tracks[t].end_sample();
                            self.project
                                .insert_buffer_on_track(t, pos, it.buffer, it.name.clone());
                            self.sync_graph();
                            self.set_status(format!(
                                "Appended '{}' to Track {}",
                                it.name,
                                t + 1
                            ));
                        }
                    }
                    ClipListAction::RemoveClip(id) => {
                        if self.engine.shared.get_status() == TransportStatus::ClipPreview {
                            self.engine.send(TransportCommand::Stop);
                        }
                        self.project.clip_list.retain(|c| c.id != id);
                        self.clip_list_ui.selected_ids.retain(|&x| x != id);
                        if self.project.selected_clip_list_id == Some(id) {
                            self.project.selected_clip_list_id =
                                self.project.clip_list.first().map(|c| c.id);
                        }
                        self.clip_list_ui.sanitize(&self.project);
                    }
                    ClipListAction::RemoveSelectedClips(ids) => {
                        if self.engine.shared.get_status() == TransportStatus::ClipPreview {
                            self.engine.send(TransportCommand::Stop);
                        }
                        let before = self.project.clip_list.len();
                        self.project.clip_list.retain(|c| !ids.contains(&c.id));
                        let removed = before.saturating_sub(self.project.clip_list.len());
                        self.clip_list_ui.selected_ids.clear();
                        self.project.selected_clip_list_id =
                            self.project.clip_list.first().map(|c| c.id);
                        self.clip_list_ui.sanitize(&self.project);
                        self.set_status(format!(
                            "Removed {} selected clip(s) from Clip List",
                            removed
                        ));
                    }
                    ClipListAction::RemoveAllClips => {
                        if self.engine.shared.get_status() == TransportStatus::ClipPreview {
                            self.engine.send(TransportCommand::Stop);
                        }
                        let removed = self.project.clip_list.len();
                        self.project.clip_list.clear();
                        self.project.selected_clip_list_id = None;
                        self.clip_list_ui.selected_ids.clear();
                        self.clip_list_ui.renaming_id = None;
                        self.set_status(format!("Cleared all {} clip(s) from Clip List", removed));
                    }
                    ClipListAction::CopySelectionToClipList => {
                        self.handle_shortcut(QepShortcut::CopySelectionToClipList);
                    }
                    ClipListAction::CopyInvertedToClipList => {
                        self.handle_shortcut(QepShortcut::CopyInvertedToClipList);
                    }
                    ClipListAction::StartDragClip(id) => {
                        self.timeline.dragging_clip_list_id = Some(id);
                    }
                    ClipListAction::HidePanel => {
                        self.show_clip_list = false;
                        self.set_status("Clip List hidden (click right-edge tab to reopen)");
                    }
                }
            }
        } else {
            // Compact right-edge tab so the user can reopen Clip List with 1 click!
            egui::SidePanel::right("qep_clip_list_collapsed")
                .exact_width(26.0)
                .resizable(false)
                .frame(
                    egui::Frame::none()
                        .fill(Color32::from_rgb(24, 29, 38))
                        .inner_margin(egui::Margin::symmetric(2.0, 8.0))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 66, 84))),
                )
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        let expand_btn = ui
                            .add(
                                egui::Button::new(
                                    RichText::new("◀")
                                        .font(FontId::monospace(10.5))
                                        .color(Color32::from_rgb(230, 238, 250))
                                        .strong(),
                                )
                                .fill(Color32::from_rgb(42, 52, 68))
                                .min_size(Vec2::new(20.0, 22.0)),
                            )
                            .on_hover_text("Open Clip List panel");
                        if expand_btn.clicked() {
                            self.show_clip_list = true;
                        }
                        ui.add_space(6.0);
                        let stack = format!("C\nL\nI\nP\nS\n({})", self.project.clip_list.len());
                        let tab_lbl = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(stack)
                                        .font(FontId::monospace(9.5))
                                        .color(Color32::from_rgb(155, 175, 200))
                                        .strong(),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("Click to open Clip List panel");
                        if tab_lbl.clicked() {
                            self.show_clip_list = true;
                        }
                    });
                });
        }

        // 7. Unified Vertical Studio Level Meter (left of Clip List; dedicated compact 80s readout box on top, -60..+6 dB)
        egui::SidePanel::right("qep_vertical_meter")
            .exact_width(66.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(10, 12, 16))
                    .inner_margin(egui::Margin::ZERO)
                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(58, 69, 88))),
            )
            .show(ctx, |ui| {
                draw_vertical_meter_panel(
                    ui,
                    (
                        self.meter_ballistics.bar_l_db,
                        self.meter_ballistics.bar_r_db,
                    ),
                    (
                        self.meter_ballistics.hold_l_db,
                        self.meter_ballistics.hold_r_db,
                    ),
                    self.meter_ballistics.led_db,
                    meter_mode,
                );
            });

        // 8. Bottom Selection Playback, Audition & Scrub Bar (directly below the tracks!)
        egui::TopBottomPanel::bottom("qep_bottom_playback_bar")
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(28, 33, 43))
                    .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                    .stroke(Stroke::new(1.2_f32, Color32::from_rgb(58, 69, 88))),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;

                    ui.label(
                        RichText::new("SELECTION:")
                            .font(FontId::monospace(10.0))
                            .color(Color32::from_rgb(145, 155, 170))
                            .strong(),
                    );

                    if ui.button("1 Sel").on_hover_text("Play Selection (1)").clicked() {
                        self.play_selection();
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("2 Over").color(Color32::WHITE).strong())
                                .fill(Color32::from_rgb(45, 76, 108)),
                        )
                        .on_hover_text("Play Over Selection — audition splice before delete! (2)")
                        .clicked()
                    {
                        self.play_over_selection();
                    }
                    if ui.button("3 Before").on_hover_text("Play Before Selection (3)").clicked() {
                        self.play_before_selection();
                    }
                    if ui.button("4 After").on_hover_text("Play After Selection (4)").clicked() {
                        self.play_after_selection();
                    }
                    if ui.button("5 Start").on_hover_text("Play Start of Selection (5)").clicked() {
                        self.play_start_of_selection();
                    }
                    if ui.button("6 End").on_hover_text("Play End of Selection (6)").clicked() {
                        self.play_end_of_selection();
                    }
                    if ui
                        .button(format!("Jump ({}J)", MOD_PRIMARY))
                        .on_hover_text(format!(
                            "Audition Jump: start playing T seconds before selection ({}J)",
                            MOD_PRIMARY
                        ))
                        .clicked()
                    {
                        self.audition_jump();
                    }

                    let loop_btn = egui::Button::new("Loop (L)").fill(if self.project.loop_enabled {
                        Color32::from_rgb(35, 115, 70)
                    } else {
                        Color32::from_rgb(36, 40, 48)
                    });
                    if ui.add(loop_btn).on_hover_text("Loop Selection (L)").clicked() {
                        self.project.loop_enabled = !self.project.loop_enabled;
                    }

                    ui.separator();

                    // Audition Time (0.5s .. 10.0s, F5/F6 or Cmd/Ctrl+[/])
                    ui.label(
                        RichText::new("AUDITION:")
                            .font(FontId::monospace(10.0))
                            .color(Color32::from_rgb(145, 155, 170))
                            .strong(),
                    );
                    if ui
                        .button("-")
                        .on_hover_text(format!("Decrease Audition 0.5s (F6 / {}[)", MOD_PRIMARY))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::AuditionDecrease);
                    }
                    ui.label(
                        RichText::new(format!("{:.1} s", self.project.audition_secs))
                            .font(FontId::monospace(12.0))
                            .color(Color32::from_rgb(245, 210, 75))
                            .strong(),
                    );
                    if ui
                        .button("+")
                        .on_hover_text(format!("Increase Audition 0.5s (F5 / {}])", MOD_PRIMARY))
                        .clicked()
                    {
                        self.handle_shortcut(QepShortcut::AuditionIncrease);
                    }

                    ui.separator();

                    // Scrub Controls (B / Scrub Wheel Slider / N)
                    ui.label(
                        RichText::new("SCRUB:")
                            .font(FontId::monospace(10.0))
                            .color(Color32::from_rgb(145, 155, 170))
                            .strong(),
                    );
                    if ui.small_button("◀ B").on_hover_text("Scrub slower / reverse (B)").clicked() {
                        self.handle_shortcut(QepShortcut::ScrubDecrease);
                    }
                    let scrub_sl = ui.add(
                        egui::Slider::new(&mut self.scrub_speed, -2.0..=2.0)
                            .step_by(0.25)
                            .show_value(true)
                            .custom_formatter(|v, _| format!("{:+.1}x", v)),
                    );
                    if scrub_sl.changed() {
                        if self.scrub_speed.abs() < 0.05 {
                            self.stop_all();
                        } else {
                            self.engine.send(TransportCommand::PlayScrub {
                                from: self.project.playhead,
                                speed: self.scrub_speed,
                            });
                        }
                    }
                    if scrub_sl.drag_stopped() {
                        self.scrub_speed = 0.0;
                        self.stop_all();
                    }
                    if ui.small_button("N ▶").on_hover_text("Scrub faster / forward (N)").clicked() {
                        self.handle_shortcut(QepShortcut::ScrubIncrease);
                    }
                });
            });

        // Collect dropped OS files once; if the timeline doesn't claim them (track or STEREO OUT drop),
        // we fall back to importing them into the Clip List below!
        let os_dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        let _ = clip_list_rect;

        // 9. Central Timeline Well — deep pitch-dark obsidian contrasting sharply with slate UI chrome
        let hw_in_channels = self.engine.shared.input_channels();
        let timeline_actions = egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(8, 10, 13))
                    .inner_margin(egui::Margin {
                        left: 4.0,
                        right: 4.0,
                        top: 4.0,
                        bottom: 0.0,
                    }),
            )
            .show(ctx, |ui| {
                let live_recs: Vec<LiveRecPreview<'_>> = self
                    .active_rec
                    .as_ref()
                    .filter(|r| r.punched_in)
                    .map(|r| {
                        r.tracks
                            .iter()
                            .map(|tr| LiveRecPreview {
                                track_idx: tr.track_idx,
                                start_sample: r.start_sample,
                                input_sr: tr.input_sr,
                                samples: &tr.raw_l,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let is_recording = matches!(
                    status,
                    TransportStatus::Recording | TransportStatus::RecordingPreRoll
                );
                draw_timeline(
                    ui,
                    &mut self.project,
                    &mut self.timeline,
                    is_active,
                    is_recording,
                    &live_recs,
                    hw_in_channels,
                    &self.engine.input_channel_names,
                )
            })
            .inner;

        let timeline_handled_os_drop = timeline_actions.iter().any(|a| {
            matches!(
                a,
                TimelineAction::DropExternalFiles { .. }
                    | TimelineAction::DropExternalFilesNewTrack { .. }
            )
        });
        if !os_dropped.is_empty() && !timeline_handled_os_drop {
            self.import_files_to_clip_list(os_dropped);
        }

        for act in timeline_actions {
            if !matches!(act, TimelineAction::Seek(_) | TimelineAction::GraphChanged) {
                crate::crash_log::record_action(format!("Timeline::{:?}", act));
            }
            match act {
                TimelineAction::Seek(s) => {
                    if !matches!(
                        status,
                        TransportStatus::Recording | TransportStatus::RecordingPreRoll
                    ) {
                        self.engine.send(TransportCommand::Seek(s));
                    }
                }
                TimelineAction::GraphChanged => {
                    self.project.modified = true;
                    self.sync_graph();
                }
                TimelineAction::RoutingChanged => {
                    self.engine.sync_routing(&self.project);
                    if let Some(err) = self.engine.last_error.take() {
                        self.set_status(format!("Audio warning: {}", err));
                    }
                }
                TimelineAction::AddTrack => {
                    if self.add_track_with_prefs().is_some() {
                        self.timeline.focus_new_track_view();
                        self.sync_graph();
                        self.set_status(format!(
                            "Added Track {} ({}/{})",
                            self.project.track_count(),
                            self.project.track_count(),
                            MAX_TRACKS
                        ));
                    }
                }
                TimelineAction::RemoveTrack(idx) => {
                    if self.project.remove_track(idx) {
                        self.open_eq_track = None;
                        self.open_comp_track = None;
                        self.open_slm_track = None;
                        self.open_lim_track = None;
                        self.open_rvb_track = None;
                        self.open_dly_track = None;
                        self.open_clip_fx = None;
                        self.timeline.reset_track_heights();
                        self.sync_graph();
                        self.set_status(format!(
                            "Removed Track {} ({} tracks remaining)",
                            idx + 1,
                            self.project.track_count()
                        ));
                    }
                }
                TimelineAction::RemoveSelectedTracks => {
                    let removed = self.project.remove_selected_tracks();
                    if removed > 0 {
                        self.open_eq_track = None;
                        self.open_comp_track = None;
                        self.open_slm_track = None;
                        self.open_lim_track = None;
                        self.open_rvb_track = None;
                        self.open_dly_track = None;
                        self.open_clip_fx = None;
                        self.timeline.reset_track_heights();
                        self.sync_graph();
                        self.set_status(format!(
                            "Removed {} track(s) ({} remaining)",
                            removed,
                            self.project.track_count()
                        ));
                    }
                }
                TimelineAction::OpenEq(t_idx) => {
                    if self.open_eq_track == Some(t_idx) {
                        self.open_eq_track = None;
                    } else {
                        self.open_eq_track = Some(t_idx);
                    }
                }
                TimelineAction::ToggleEq(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        let tr = &mut self.project.tracks[t_idx];
                        tr.eq.enabled = !tr.eq.enabled;
                        let on = tr.eq.enabled;
                        self.project.modified = true;
                        self.sync_graph();
                        self.set_status(format!(
                            "Track {} 4-Band EQ: {}",
                            t_idx + 1,
                            if on { "ON" } else { "Bypassed" }
                        ));
                    }
                }
                TimelineAction::OpenComp(t_idx) => {
                    if self.open_comp_track == Some(t_idx) {
                        self.open_comp_track = None;
                    } else {
                        self.open_comp_track = Some(t_idx);
                    }
                }
                TimelineAction::ToggleComp(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        let tr = &mut self.project.tracks[t_idx];
                        tr.comp.enabled = !tr.comp.enabled;
                        if tr.comp.enabled && tr.comp.amount < 0.01 {
                            tr.comp.amount = 0.35;
                        }
                        let on = tr.comp.enabled;
                        self.project.modified = true;
                        self.sync_graph();
                        self.set_status(format!(
                            "Track {} Compressor (CMP): {}",
                            t_idx + 1,
                            if on { "ON" } else { "Bypassed" }
                        ));
                    }
                }
                TimelineAction::OpenSlm(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        if !self.project.tracks[t_idx].slm.enabled {
                            // One-click instant broadcast rescue: engage SLM immediately on first click!
                            self.project.tracks[t_idx].slm.enabled = true;
                            self.project.modified = true;
                            self.sync_graph();
                            self.open_slm_track = Some(t_idx);
                            self.set_status(format!(
                                "Track {} Soft Limiter (SLM) ON — taming peaks & leveling dynamics",
                                t_idx + 1
                            ));
                        } else if self.open_slm_track == Some(t_idx) {
                            self.open_slm_track = None;
                        } else {
                            self.open_slm_track = Some(t_idx);
                        }
                    }
                }
                TimelineAction::ToggleSlm(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        let tr = &mut self.project.tracks[t_idx];
                        tr.slm.enabled = !tr.slm.enabled;
                        let on = tr.slm.enabled;
                        self.project.modified = true;
                        self.sync_graph();
                        self.set_status(format!(
                            "Track {} Soft Limiter (SLM): {}",
                            t_idx + 1,
                            if on { "ON" } else { "Bypassed" }
                        ));
                    }
                }
                TimelineAction::OpenLim(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        if self.open_lim_track == Some(t_idx) {
                            self.open_lim_track = None;
                        } else {
                            self.open_lim_track = Some(t_idx);
                        }
                    }
                }
                TimelineAction::ToggleLim(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        let tr = &mut self.project.tracks[t_idx];
                        tr.limiter.enabled = !tr.limiter.enabled;
                        let on = tr.limiter.enabled;
                        self.project.modified = true;
                        self.sync_graph();
                        self.set_status(format!(
                            "Track {} Brickwall Limiter (LIM): {}",
                            t_idx + 1,
                            if on { "ON" } else { "Bypassed" }
                        ));
                    }
                }
                TimelineAction::OpenReverb(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        if self.open_rvb_track == Some(t_idx) {
                            self.open_rvb_track = None;
                        } else {
                            self.open_rvb_track = Some(t_idx);
                        }
                    }
                }
                TimelineAction::ToggleReverb(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        let tr = &mut self.project.tracks[t_idx];
                        tr.reverb.enabled = !tr.reverb.enabled;
                        let on = tr.reverb.enabled;
                        self.project.modified = true;
                        self.sync_graph();
                        self.set_status(format!(
                            "Track {} Reverb (RVB): {}",
                            t_idx + 1,
                            if on { "ON" } else { "Bypassed" }
                        ));
                    }
                }
                TimelineAction::OpenDelay(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        if self.open_dly_track == Some(t_idx) {
                            self.open_dly_track = None;
                        } else {
                            self.open_dly_track = Some(t_idx);
                        }
                    }
                }
                TimelineAction::ToggleDelay(t_idx) => {
                    if t_idx < self.project.tracks.len() {
                        let tr = &mut self.project.tracks[t_idx];
                        tr.delay.enabled = !tr.delay.enabled;
                        let on = tr.delay.enabled;
                        self.project.modified = true;
                        self.sync_graph();
                        self.set_status(format!(
                            "Track {} Delay (DLY): {}",
                            t_idx + 1,
                            if on { "ON" } else { "Bypassed" }
                        ));
                    }
                }
                TimelineAction::OpenMasterEq => {
                    self.open_master_eq = !self.open_master_eq;
                }
                TimelineAction::OpenMasterComp => {
                    self.open_master_comp = !self.open_master_comp;
                }
                TimelineAction::OpenMasterLimiter => {
                    self.open_master_limiter = !self.open_master_limiter;
                }
                TimelineAction::MakeTrackMono { track_idx, source } => {
                    self.start_bg_make_track_mono(track_idx, source);
                }
                TimelineAction::MakeClipMono {
                    track_idx,
                    clip_id,
                    source,
                } => {
                    if let Some(name) =
                        self.project
                            .make_clip_mono_to_clip_list(track_idx, clip_id, source)
                    {
                        if let Some(last) = self.project.clip_list.last() {
                            self.backup_cliplist_buffer_if_enabled(last.buffer.clone());
                        }
                        self.set_status(format!(
                            "Added '{}' to Clip List ({})",
                            name,
                            source.label()
                        ));
                    }
                }
                TimelineAction::RippleDelete => self.handle_shortcut(QepShortcut::RippleDelete),
                TimelineAction::SplitClipAtPlayhead => {
                    self.handle_shortcut(QepShortcut::SplitClipAtPlayhead)
                }
                TimelineAction::Erase => self.handle_shortcut(QepShortcut::Erase),
                TimelineAction::CropBoth => self.handle_shortcut(QepShortcut::CropBoth),
                TimelineAction::Cut => self.handle_shortcut(QepShortcut::Cut),
                TimelineAction::Copy => self.handle_shortcut(QepShortcut::Copy),
                TimelineAction::Paste => self.handle_shortcut(QepShortcut::Paste),
                TimelineAction::ClearTrack(t_idx) => {
                    self.project.clear_track(t_idx);
                    self.sync_graph();
                    self.set_status(format!("Cleared all audio on Track {}", t_idx + 1));
                }
                TimelineAction::DuplicateClip { track_idx, clip_id } => {
                    if self.project.duplicate_clip(track_idx, clip_id) {
                        self.sync_graph();
                        self.set_status("Duplicated clip");
                    }
                }
                TimelineAction::ToggleMuteClip { track_idx, clip_id } => {
                    if let Some(muted) = self.project.toggle_mute_clips(&[(track_idx, clip_id)]) {
                        self.sync_graph();
                        self.set_status(if muted {
                            "Muted clip(s)"
                        } else {
                            "Unmuted clip(s)"
                        });
                    }
                }
                TimelineAction::OpenClipFx { track_idx, clip_id } => {
                    if self.open_clip_fx == Some((track_idx, clip_id)) {
                        self.open_clip_fx = None;
                    } else {
                        self.open_clip_fx = Some((track_idx, clip_id));
                    }
                }
                TimelineAction::ToggleClipFx { track_idx, clip_id } => {
                    if let Some(tr) = self.project.tracks.get_mut(track_idx) {
                        if let Some(clip) = tr.clips.iter_mut().find(|c| c.id == clip_id) {
                            clip.fx.enabled = !clip.fx.enabled;
                            let on = clip.fx.enabled;
                            let has_cfg = clip.fx.has_any_configured();
                            let cname = clip.name.clone();
                            self.project.modified = true;
                            self.sync_graph();
                            self.set_status(if !has_cfg {
                                format!(
                                    "Clip '{}' FX {} (click FX to add Pan/EQ/CMP/DLY/RVB)",
                                    cname,
                                    if on { "Enabled" } else { "Bypassed" }
                                )
                            } else {
                                format!(
                                    "Clip '{}' FX: {}",
                                    cname,
                                    if on { "ON" } else { "Bypassed" }
                                )
                            });
                        }
                    }
                }
                TimelineAction::ExportClipReversedToClipList { track_idx, clip_id } => {
                    if let Some((item_id, rev_name)) =
                        self.project.export_clip_reversed_to_clip_list(track_idx, clip_id)
                    {
                        self.project.selected_clip_list_id = Some(item_id);
                        self.clip_list_ui.select_only(item_id);
                        if let Some(last) = self.project.clip_list.iter().find(|c| c.id == item_id) {
                            self.backup_cliplist_buffer_if_enabled(last.buffer.clone());
                        }
                        self.set_status(format!("Exported '{}' (Reversed) to Clip List", rev_name));
                    }
                }
                TimelineAction::OverrideClipMono {
                    track_idx,
                    clip_id,
                    use_right,
                } => {
                    if self
                        .project
                        .override_clip_mono_in_place(track_idx, clip_id, use_right)
                    {
                        self.sync_graph();
                        self.set_status(if use_right {
                            "Applied RIGHT MONO Override (R → L+R)"
                        } else {
                            "Applied LEFT MONO Override (L → L+R)"
                        });
                    }
                }
                TimelineAction::ImportAudioAt { track_idx, sample } => {
                    self.open_audio_dialog_at(track_idx, sample);
                }
                TimelineAction::GroupSelectedClips(clips) => {
                    if let Some(gid) = self.project.group_clips(&clips) {
                        let members = self.project.clips_in_group(gid);
                        self.timeline.selected_clips = members.clone();
                        self.sync_graph();
                        self.set_status(format!(
                            "Grouped {} clips into synced Clip Group",
                            members.len()
                        ));
                    }
                }
                TimelineAction::RemoveFromClipGroup { track_idx, clip_id } => {
                    if self.project.remove_clip_from_group(track_idx, clip_id) {
                        self.timeline
                            .selected_clips
                            .retain(|&x| x != (track_idx, clip_id));
                        self.sync_graph();
                        self.set_status("Removed clip from Clip Group");
                    }
                }
                TimelineAction::UngroupClipGroup(gid) => {
                    let n = self.project.ungroup_clip_group(gid);
                    if n > 0 {
                        self.timeline.selected_clips.clear();
                        self.sync_graph();
                        self.set_status(format!("Ungrouped {} clip(s)", n));
                    }
                }
                TimelineAction::DeleteClipOrGroup { track_idx, clip_id } => {
                    let n = self.project.delete_clip_or_group(track_idx, clip_id);
                    if n > 0 {
                        self.timeline.selected_clips.clear();
                        self.timeline.selected_clip = None;
                        self.sync_graph();
                        self.set_status(if n > 1 {
                            format!("Deleted Clip Group ({} clips)", n)
                        } else {
                            "Deleted clip".to_string()
                        });
                    }
                }
                TimelineAction::DeleteSelectedClips(clips) => {
                    let n = self.project.delete_clips_list(&clips);
                    if n > 0 {
                        self.timeline.selected_clips.clear();
                        self.timeline.selected_clip = None;
                        self.sync_graph();
                        self.set_status(format!("Deleted {} selected clip(s)", n));
                    }
                }
                TimelineAction::InsertSilence(secs) => {
                    self.project.insert_silence(secs);
                    self.sync_graph();
                    self.set_status(format!("Inserted {:.1}s silence at Playhead", secs));
                }
                TimelineAction::FadeIn => self.handle_shortcut(QepShortcut::FadeIn),
                TimelineAction::FadeOut => self.handle_shortcut(QepShortcut::FadeOut),
                TimelineAction::GainDelta(d) => {
                    if self.project.nudge_selection_db(d) {
                        self.sync_graph();
                        self.set_status(format!("Selection Gain {:+.0} dB", d));
                    }
                }
                TimelineAction::OpenNormalizeDialog => self.show_normalize_dialog = true,
                TimelineAction::AddMarkerAt(s) => {
                    self.project.add_marker(s, None);
                    self.set_status(format!(
                        "Marker added at {}",
                        format_timecode_full(s, self.project.sample_rate)
                    ));
                }
                TimelineAction::DeleteAllMarkers => {
                    let n = self.project.clear_all_markers();
                    if n > 0 {
                        self.set_status(format!("Deleted all {} marker(s)", n));
                    }
                }
                TimelineAction::CopySelectionToClipList => {
                    self.handle_shortcut(QepShortcut::CopySelectionToClipList);
                }
                TimelineAction::CopyInvertedToClipList => {
                    self.handle_shortcut(QepShortcut::CopyInvertedToClipList);
                }
                TimelineAction::DropClipListItem {
                    clip_list_id,
                    track_idx,
                    sample,
                } => {
                    if let Some(it) = self
                        .project
                        .clip_list
                        .iter()
                        .find(|c| c.id == clip_list_id)
                        .cloned()
                    {
                        self.project.focused_track = track_idx;
                        self.project
                            .insert_buffer_on_track(track_idx, sample, it.buffer, it.name.clone());
                        self.sync_graph();
                        self.set_status(format!(
                            "Dropped '{}' onto Track {} at {}",
                            it.name,
                            track_idx + 1,
                            format_timecode_full(sample, self.project.sample_rate)
                        ));
                    }
                }
                TimelineAction::DropClipListItemNewTrack {
                    clip_list_id,
                    sample,
                } => {
                    if let Some(it) = self
                        .project
                        .clip_list
                        .iter()
                        .find(|c| c.id == clip_list_id)
                        .cloned()
                    {
                        if let Some(new_t) = self.add_track_with_prefs() {
                            self.project.select_only_track(new_t);
                            self.project
                                .insert_buffer_on_track(new_t, sample, it.buffer, it.name.clone());
                            self.timeline.focus_new_track_view();
                            self.sync_graph();
                            self.set_status(format!(
                                "Created Track {} & dropped '{}' at {}",
                                new_t + 1,
                                it.name,
                                format_timecode_full(sample, self.project.sample_rate)
                            ));
                        } else {
                            self.set_status(format!("Maximum {} tracks reached", MAX_TRACKS));
                        }
                    }
                }
                TimelineAction::DropExternalFiles {
                    paths,
                    track_idx,
                    sample,
                } => {
                    self.project.focused_track = track_idx;
                    self.import_files_onto_track(paths, track_idx, sample);
                }
                TimelineAction::DropExternalFilesNewTrack { paths, sample } => {
                    if let Some(new_t) = self.add_track_with_prefs() {
                        self.project.select_only_track(new_t);
                        self.timeline.focus_new_track_view();
                        self.import_files_onto_track(paths, new_t, sample);
                    } else {
                        self.set_status(format!("Maximum {} tracks reached", MAX_TRACKS));
                    }
                }
                TimelineAction::AutoPointsCopied(n) => {
                    self.last_copy_was_auto = true;
                    self.sync_os_clipboard_marker = true;
                    self.set_status(format!(
                        "Copied {} automation point(s) — Right-click anywhere to Paste Automation",
                        n
                    ));
                }
                TimelineAction::AutoPointsPasted {
                    track_idx,
                    count,
                    sample,
                } => {
                    self.set_status(format!(
                        "Pasted {} automation point(s) on Track {} at {}",
                        count,
                        track_idx + 1,
                        format_timecode_full(sample, self.project.sample_rate)
                    ));
                }
            }
        }

        // 8. Modals (Audio Settings, Normalize, Go To Time, Shortcuts Reference, Exit Confirm)
        self.draw_dialogs(ctx);

        // Ensure OS text clipboard is non-empty after Copy/Cut so egui-winit always dispatches Event::Paste on Cmd/Ctrl+V
        if self.sync_os_clipboard_marker {
            self.sync_os_clipboard_marker = false;
            ctx.copy_text("TinyDAW Audio Clip".to_string());
        }
    }
}

impl ObaeApp {
    fn draw_dialogs(&mut self, ctx: &egui::Context) {
        // Separate compact 3-Band EQ window
        if let Some(t_idx) = self.open_eq_track {
            if t_idx < self.project.tracks.len() {
                let mut open = true;
                let changed = draw_eq_window(ctx, &mut self.project.tracks[t_idx], t_idx, &mut open);
                if changed {
                    self.project.modified = true;
                    self.sync_graph();
                }
                if !open {
                    self.open_eq_track = None;
                }
            } else {
                self.open_eq_track = None;
            }
        }

        // Separate compact 1:2.4 One-Knob Compressor window
        if let Some(t_idx) = self.open_comp_track {
            if t_idx < self.project.tracks.len() {
                let mut open = true;
                let gr = self.engine.shared.get_track_gr_db(t_idx);
                let changed =
                    draw_comp_window(ctx, &mut self.project.tracks[t_idx], t_idx, gr, &mut open);
                if changed {
                    self.project.modified = true;
                    self.sync_graph();
                }
                if !open {
                    self.open_comp_track = None;
                }
            } else {
                self.open_comp_track = None;
            }
        }

        // Separate compact Broadcast Soft Limiter (SLM) window
        if let Some(t_idx) = self.open_slm_track {
            if t_idx < self.project.tracks.len() {
                let mut open = true;
                let gr = self.engine.shared.get_track_slm_gr_db(t_idx);
                let out = draw_slm_window(ctx, &mut self.project.tracks[t_idx], t_idx, gr, &mut open);
                if out.changed {
                    self.project.modified = true;
                    self.sync_graph();
                }
                if out.bake_clicked {
                    if self.project.bake_soft_limiter_on_track(t_idx) {
                        self.sync_graph();
                        self.set_status(format!(
                            "Baked Soft Limiter into Track {} — press Q to Peak Normalize for broadcast!",
                            t_idx + 1
                        ));
                    } else {
                        self.set_status(format!("Track {} has no clips to bake", t_idx + 1));
                    }
                }
                if !open {
                    self.open_slm_track = None;
                }
            } else {
                self.open_slm_track = None;
            }
        }

        // Separate compact Per-Track Brickwall Limiter (LIM) window
        if let Some(t_idx) = self.open_lim_track {
            if t_idx < self.project.tracks.len() {
                let mut open = true;
                let gr = self.engine.shared.get_track_lim_gr_db(t_idx);
                let changed = draw_track_limiter_window(
                    ctx,
                    &mut self.project.tracks[t_idx],
                    t_idx,
                    gr,
                    &mut open,
                );
                if changed {
                    self.project.modified = true;
                    self.sync_graph();
                }
                if !open {
                    self.open_lim_track = None;
                }
            } else {
                self.open_lim_track = None;
            }
        }

        // Separate compact Per-Track Stereo Reverb (RVB) window
        if let Some(t_idx) = self.open_rvb_track {
            if t_idx < self.project.tracks.len() {
                let mut open = true;
                let changed =
                    draw_reverb_window(ctx, &mut self.project.tracks[t_idx], t_idx, &mut open);
                if changed {
                    self.project.modified = true;
                    self.sync_graph();
                }
                if !open {
                    self.open_rvb_track = None;
                }
            } else {
                self.open_rvb_track = None;
            }
        }

        // Separate compact Per-Track Stereo Delay (DLY) window
        if let Some(t_idx) = self.open_dly_track {
            if t_idx < self.project.tracks.len() {
                let mut open = true;
                let changed =
                    draw_delay_window(ctx, &mut self.project.tracks[t_idx], t_idx, &mut open);
                if changed {
                    self.project.modified = true;
                    self.sync_graph();
                }
                if !open {
                    self.open_dly_track = None;
                }
            } else {
                self.open_dly_track = None;
            }
        }

        // Stereo Out (Master Bus) floating windows: 3-Band EQ, 1:2.4 Comp, Broadcast Limiter
        if self.open_master_eq {
            let mut open = self.open_master_eq;
            let changed = draw_master_eq_window(ctx, &mut self.project.master, &mut open);
            if changed {
                self.project.modified = true;
                self.sync_graph();
            }
            self.open_master_eq = open;
        }
        if self.open_master_comp {
            let mut open = self.open_master_comp;
            let gr = self.engine.shared.get_master_comp_gr_db();
            let changed = draw_master_comp_window(ctx, &mut self.project.master, gr, &mut open);
            if changed {
                self.project.modified = true;
                self.sync_graph();
            }
            self.open_master_comp = open;
        }
        if self.open_master_limiter {
            let mut open = self.open_master_limiter;
            let gr = self.engine.shared.get_master_lim_gr_db();
            let changed =
                draw_master_limiter_window(ctx, &mut self.project.master, gr, &mut open);
            if changed {
                self.project.modified = true;
                self.sync_graph();
            }
            self.open_master_limiter = open;
        }

        // Export Audio Settings Dialog (supports BOTH single clip & multi-clip Bulk Export!)
        if let Some(target) = self.pending_export.clone() {
            let mut open = true;
            let mut do_export = false;
            let mut cancel_clicked = false;
            let (title, is_bulk, bulk_count, total_dur_secs, any_stereo) = match &target {
                ExportTarget::Single(buf, name) => (
                    format!(
                        "{}  ({}, {})",
                        name,
                        format_timecode_full(buf.len(), buf.sample_rate),
                        if buf.is_stereo() { "Stereo" } else { "Mono" }
                    ),
                    false,
                    1_usize,
                    buf.len() as f64 / buf.sample_rate.max(1) as f64,
                    buf.is_stereo(),
                ),
                ExportTarget::Bulk(items) => {
                    let tot_s: f64 = items
                        .iter()
                        .map(|(b, _)| b.len() as f64 / b.sample_rate.max(1) as f64)
                        .sum();
                    let st = items.iter().any(|(b, _)| b.is_stereo());
                    (
                        format!(
                            "{} selected clips (exported with Clip List names)",
                            items.len()
                        ),
                        true,
                        items.len(),
                        tot_s,
                        st,
                    )
                }
            };

            egui::Window::new(if is_bulk {
                "Bulk Export Clips — Format & Encoding"
            } else {
                "Export Audio — Format & Encoding"
            })
            .open(&mut open)
            .resizable(false)
            .default_width(385.0)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(if is_bulk { "Items:" } else { "Item:" })
                            .color(Color32::from_rgb(150, 160, 175)),
                    );
                    ui.label(RichText::new(&title).strong());
                });

                ui.separator();

                // Format selector
                egui::ComboBox::from_label("Format")
                    .selected_text(self.export_options.format.label())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.export_options.format,
                            ExportFormat::Wav,
                            ExportFormat::Wav.label(),
                        );
                        ui.selectable_value(
                            &mut self.export_options.format,
                            ExportFormat::Mp3,
                            ExportFormat::Mp3.label(),
                        );
                        #[cfg(target_os = "macos")]
                        {
                            ui.selectable_value(
                                &mut self.export_options.format,
                                ExportFormat::Aiff,
                                ExportFormat::Aiff.label(),
                            );
                            ui.selectable_value(
                                &mut self.export_options.format,
                                ExportFormat::M4a,
                                ExportFormat::M4a.label(),
                            );
                            ui.selectable_value(
                                &mut self.export_options.format,
                                ExportFormat::Caf,
                                ExportFormat::Caf.label(),
                            );
                        }
                    });

                // Sample Rate selector
                let sr_choices: &[u32] = match self.export_options.format {
                    ExportFormat::Mp3 => &[44100, 48000],
                    _ => &[44100, 48000, 96000],
                };
                if self.export_options.format == ExportFormat::Mp3
                    && self.export_options.sample_rate > 48000
                {
                    self.export_options.sample_rate = 48000;
                }
                egui::ComboBox::from_label("Sample Rate")
                    .selected_text(format!("{} Hz", self.export_options.sample_rate))
                    .show_ui(ui, |ui| {
                        for &sr in sr_choices {
                            ui.selectable_value(
                                &mut self.export_options.sample_rate,
                                sr,
                                format!("{} Hz", sr),
                            );
                        }
                    });

                // Format-specific encoding options
                match self.export_options.format {
                    ExportFormat::Wav => {
                        egui::ComboBox::from_label("Bit Depth")
                            .selected_text(self.export_options.wav_bit_depth.label())
                            .show_ui(ui, |ui| {
                                for d in [
                                    WavBitDepth::Int16,
                                    WavBitDepth::Int24,
                                    WavBitDepth::Float32,
                                ] {
                                    ui.selectable_value(
                                        &mut self.export_options.wav_bit_depth,
                                        d,
                                        d.label(),
                                    );
                                }
                            });
                    }
                    ExportFormat::Mp3 => {
                        egui::ComboBox::from_label("MP3 Bitrate")
                            .selected_text(format!(
                                "{} kbps (CBR)",
                                self.export_options.mp3_bitrate_kbps
                            ))
                            .show_ui(ui, |ui| {
                                for &br in &[128_u16, 192, 256, 320] {
                                    ui.selectable_value(
                                        &mut self.export_options.mp3_bitrate_kbps,
                                        br,
                                        format!("{} kbps", br),
                                    );
                                }
                            });
                    }
                    #[cfg(target_os = "macos")]
                    _ => {}
                }

                // Channel Mode selector
                egui::ComboBox::from_label("Channels")
                    .selected_text(self.export_options.channels.label())
                    .show_ui(ui, |ui| {
                        for ch in [
                            ExportChannels::KeepOriginal,
                            ExportChannels::Stereo,
                            ExportChannels::Mono,
                        ] {
                            ui.selectable_value(
                                &mut self.export_options.channels,
                                ch,
                                ch.label(),
                            );
                        }
                    });

                ui.add_space(4.0);

                // Quick broadcast preset pills + estimated total size
                ui.horizontal(|ui| {
                    if ui.small_button("Broadcast WAV 48k/24b").clicked() {
                        self.export_options = ExportOptions::default();
                    }
                    if ui.small_button("CD WAV 44.1k/16b").clicked() {
                        self.export_options.format = ExportFormat::Wav;
                        self.export_options.sample_rate = 44100;
                        self.export_options.wav_bit_depth = WavBitDepth::Int16;
                    }
                    if ui.small_button("MP3 320k").clicked() {
                        self.export_options.format = ExportFormat::Mp3;
                        self.export_options.sample_rate = 48000;
                        self.export_options.mp3_bitrate_kbps = 320;
                    }
                });

                let out_ch = match self.export_options.channels {
                    ExportChannels::KeepOriginal => if any_stereo { 2.0 } else { 1.0 },
                    ExportChannels::Stereo => 2.0,
                    ExportChannels::Mono => 1.0,
                };
                let est_bytes: f64 = match self.export_options.format {
                    ExportFormat::Wav => {
                        let bps = match self.export_options.wav_bit_depth {
                            WavBitDepth::Int16 => 2.0,
                            WavBitDepth::Int24 => 3.0,
                            WavBitDepth::Float32 => 4.0,
                        };
                        total_dur_secs * self.export_options.sample_rate as f64 * out_ch * bps
                    }
                    ExportFormat::Mp3 => {
                        total_dur_secs
                            * (self.export_options.mp3_bitrate_kbps as f64 * 1000.0 / 8.0)
                    }
                    #[cfg(target_os = "macos")]
                    ExportFormat::M4a => total_dur_secs * (256_000.0 / 8.0),
                    #[cfg(target_os = "macos")]
                    _ => total_dur_secs * self.export_options.sample_rate as f64 * out_ch * 3.0,
                };
                let est_lbl = if est_bytes >= 1_048_576.0 {
                    format!("Est. total size: {:.2} MB", est_bytes / 1_048_576.0)
                } else {
                    format!("Est. total size: {:.0} KB", (est_bytes / 1024.0).max(1.0))
                };
                ui.label(
                    RichText::new(est_lbl)
                        .font(FontId::monospace(10.5))
                        .color(Color32::from_rgb(145, 160, 178)),
                );

                ui.separator();
                ui.horizontal(|ui| {
                    let btn_txt = if is_bulk {
                        format!(
                            "Choose Folder & Export {} .{} Files...",
                            bulk_count,
                            self.export_options.format.extension()
                        )
                    } else {
                        format!("Export .{}...", self.export_options.format.extension())
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(btn_txt).color(Color32::WHITE).strong())
                                .fill(Color32::from_rgb(35, 115, 70)),
                        )
                        .clicked()
                    {
                        do_export = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

            if do_export {
                self.pending_export = None;
                match target {
                    ExportTarget::Single(buf, default_name) => {
                        self.execute_export_save(buf, &default_name);
                    }
                    ExportTarget::Bulk(items) => {
                        self.execute_bulk_export_save(items);
                    }
                }
            } else if !open || cancel_clicked {
                self.pending_export = None;
            }
        }

        if self.show_audio_settings {
            let mut open = self.show_audio_settings;
            let mut apply_clicked = false;
            egui::Window::new("Audio Devices & Driver Setup")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(if cfg!(target_os = "macos") {
                            "Driver Backend: CoreAudio (macOS)"
                        } else if cfg!(target_os = "windows") {
                            "Driver Backend: WASAPI (Windows)"
                        } else {
                            "Driver Backend: ALSA / PipeWire (Linux)"
                        })
                        .strong(),
                    );
                    ui.add_space(6.0);

                    egui::ComboBox::from_label("Output Device")
                        .selected_text(&self.selected_output_dev)
                        .show_ui(ui, |ui| {
                            for dev in &self.output_devices {
                                ui.selectable_value(
                                    &mut self.selected_output_dev,
                                    dev.clone(),
                                    dev,
                                );
                            }
                        });

                    egui::ComboBox::from_label("Input Device")
                        .selected_text(&self.selected_input_dev)
                        .show_ui(ui, |ui| {
                            for dev in &self.input_devices {
                                ui.selectable_value(&mut self.selected_input_dev, dev.clone(), dev);
                            }
                        });

                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Detected interface input channels: {}  (select per-track In & MO/ST on each Track Header)",
                            self.engine.shared.input_channels()
                        ))
                        .size(11.0)
                        .color(Color32::from_rgb(160, 175, 195)),
                    );

                    ui.checkbox(
                        &mut self.input_monitor,
                        "Software Input Monitoring (off by default for console/hardware monitoring)",
                    );

                    ui.add_space(8.0);
                    if ui.button("Apply Audio Devices").clicked() {
                        apply_clicked = true;
                    }
                });
            self.show_audio_settings = open;
            if apply_clicked {
                self.recreate_audio_engine();
                self.show_audio_settings = false;
            }
        }

        if self.show_normalize_dialog {
            let mut open = self.show_normalize_dialog;
            let mut run_norm = false;
            egui::Window::new("Peak Normalize (Q)")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Target Peak Level (dBFS):");
                    ui.add(
                        egui::Slider::new(&mut self.project.normalize_target_db, -45.0..=0.0)
                            .suffix(" dB")
                            .step_by(0.5),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        for &preset in &[-1.0_f32, -3.0, -6.0, -9.0] {
                            if ui.small_button(format!("{} dB", preset)).clicked() {
                                self.project.normalize_target_db = preset;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    if ui.button("Normalize Now (Enter)").clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        run_norm = true;
                    }
                });
            self.show_normalize_dialog = open;
            if run_norm {
                let target = self.project.normalize_target_db;
                if self.project.normalize_selection(target) {
                    self.sync_graph();
                    self.set_status(format!("Normalized to {:.1} dBFS", target));
                } else {
                    self.set_status("Nothing to normalize on focused track");
                }
                self.show_normalize_dialog = false;
            }
        }

        if self.show_goto_dialog {
            let mut open = self.show_goto_dialog;
            let mut do_jump = false;
            egui::Window::new("Go to Time (Cmd+G)")
                .open(&mut open)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Enter timecode (HH:MM:SS.cc):");
                    let ed = ui.text_edit_singleline(&mut self.goto_input);
                    ed.request_focus();
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) || ui.button("Jump").clicked()
                    {
                        do_jump = true;
                    }
                });
            self.show_goto_dialog = open;
            if do_jump {
                if let Some(s) = parse_timecode(&self.goto_input, self.project.sample_rate) {
                    self.project.playhead = s;
                    self.engine.send(TransportCommand::Seek(s));
                    self.timeline.ensure_visible(
                        s,
                        self.timeline.last_tracks_rect.width().max(800.0),
                    );
                    self.show_goto_dialog = false;
                } else {
                    self.set_status("Invalid timecode format (use HH:MM:SS.cc)");
                }
            }
        }

        if self.show_shortcuts_dialog {
            draw_shortcuts_window(ctx, &mut self.show_shortcuts_dialog);
        }

        // Floating Clip-Based Processing (`FX`) window
        if let Some((t_idx, cid)) = self.open_clip_fx {
            if let Some(clip) = self
                .project
                .tracks
                .get_mut(t_idx)
                .and_then(|tr| tr.clips.iter_mut().find(|c| c.id == cid))
            {
                let mut open = true;
                let changed = draw_clip_fx_window(ctx, clip, t_idx, &mut open);
                if changed {
                    self.project.modified = true;
                    self.sync_graph();
                }
                if !open {
                    self.open_clip_fx = None;
                }
            } else {
                self.open_clip_fx = None;
            }
        }

        if self.show_user_guide {
            draw_user_guide_window(ctx, &mut self.show_user_guide, &mut self.user_guide_section);
        }

        if self.show_exit_confirm_dialog {
            // Subtle dim backdrop so the unsaved-changes confirmation stands out clearly
            let screen_rect = ctx.screen_rect();
            egui::Area::new(egui::Id::new("obae_exit_confirm_backdrop"))
                .order(egui::Order::Middle)
                .fixed_pos(screen_rect.min)
                .show(ctx, |ui| {
                    let resp = ui.allocate_response(screen_rect.size(), egui::Sense::click());
                    ui.painter().rect_filled(
                        screen_rect,
                        Rounding::ZERO,
                        Color32::from_rgba_unmultiplied(6, 9, 14, 155),
                    );
                    let _ = resp;
                });

            let mut do_save_and_quit = false;
            let mut do_discard_and_quit = false;
            let mut do_cancel = false;

            // Instant keyboard mnemonics: S = Save, D = Don't Save, C / Esc = Cancel!
            let (k_s, k_d, k_c) = ctx.input(|i| {
                let no_mod = !i.modifiers.command && !i.modifiers.ctrl && !i.modifiers.alt;
                (
                    no_mod && i.key_pressed(egui::Key::S),
                    no_mod && i.key_pressed(egui::Key::D),
                    (no_mod && i.key_pressed(egui::Key::C)) || i.key_pressed(egui::Key::Escape),
                )
            });
            if k_s {
                do_save_and_quit = true;
            } else if k_d {
                do_discard_and_quit = true;
            } else if k_c {
                do_cancel = true;
            }

            let make_mnemonic = |first: &str, rest: &str, col: Color32| {
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    first,
                    0.0,
                    egui::TextFormat {
                        font_id: FontId::proportional(13.0),
                        color: col,
                        underline: Stroke::new(1.3_f32, col),
                        ..Default::default()
                    },
                );
                job.append(
                    rest,
                    0.0,
                    egui::TextFormat {
                        font_id: FontId::proportional(13.0),
                        color: col,
                        ..Default::default()
                    },
                );
                job
            };

            egui::Window::new("Unsaved Project Changes")
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(390.0)
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Project \"{}\" has unsaved changes.",
                            self.project.name
                        ))
                        .size(13.5)
                        .strong()
                        .color(Color32::from_rgb(245, 248, 255)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Do you want to save your project before exiting TinyDAW?")
                            .size(12.0)
                            .color(Color32::from_rgb(190, 202, 218)),
                    );
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(make_mnemonic("S", "ave", Color32::WHITE))
                                    .fill(Color32::from_rgb(35, 118, 72)),
                            )
                            .on_hover_text("Save project and quit (Shortcut: S)")
                            .clicked()
                        {
                            do_save_and_quit = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(make_mnemonic("D", "on't Save", Color32::WHITE))
                                    .fill(Color32::from_rgb(168, 44, 44)),
                            )
                            .on_hover_text("Quit without saving (Shortcut: D)")
                            .clicked()
                        {
                            do_discard_and_quit = true;
                        }
                        if ui
                            .add(egui::Button::new(make_mnemonic(
                                "C",
                                "ancel",
                                Color32::from_rgb(230, 236, 246),
                            )))
                            .on_hover_text("Return to TinyDAW (Shortcut: C or Esc)")
                            .clicked()
                        {
                            do_cancel = true;
                        }
                    });
                    ui.add_space(2.0);
                });

            if do_save_and_quit {
                if self.save_project_dialog(false) {
                    self.stop_all();
                    self.allow_close_confirmed = true;
                    self.show_exit_confirm_dialog = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else if do_discard_and_quit {
                self.stop_all();
                self.allow_close_confirmed = true;
                self.show_exit_confirm_dialog = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if do_cancel {
                self.show_exit_confirm_dialog = false;
            }
        }

        // Crash Recovery Modal (shown on startup after an unexpected exit / force-quit / crash)
        if let Some(rec_info) = self.pending_recovery.clone() {
            let screen_rect = ctx.screen_rect();
            egui::Area::new(egui::Id::new("tinydaw_crash_recovery_backdrop"))
                .order(egui::Order::Middle)
                .fixed_pos(screen_rect.min)
                .show(ctx, |ui| {
                    let _ = ui.allocate_response(screen_rect.size(), egui::Sense::click());
                    ui.painter().rect_filled(
                        screen_rect,
                        Rounding::ZERO,
                        Color32::from_rgba_unmultiplied(6, 9, 14, 175),
                    );
                });

            let mut do_restore_all = false;
            let mut do_cancel = false;

            let (k_r, k_c) = ctx.input(|i| {
                let no_mod = !i.modifiers.command && !i.modifiers.ctrl && !i.modifiers.alt;
                (
                    no_mod && (i.key_pressed(egui::Key::R) || i.key_pressed(egui::Key::Enter)),
                    (no_mod && i.key_pressed(egui::Key::C)) || i.key_pressed(egui::Key::Escape),
                )
            });
            if k_r {
                do_restore_all = true;
            } else if k_c {
                do_cancel = true;
            }

            let make_mnemonic = |key_ch: &str, rest: &str, col: Color32| {
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    key_ch,
                    0.0,
                    egui::TextFormat {
                        font_id: FontId::proportional(13.0),
                        color: col,
                        underline: Stroke::new(1.3_f32, col),
                        ..Default::default()
                    },
                );
                job.append(
                    rest,
                    0.0,
                    egui::TextFormat {
                        font_id: FontId::proportional(13.0),
                        color: col,
                        ..Default::default()
                    },
                );
                job
            };

            egui::Window::new("TinyDAW — Crash Recovery")
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .default_width(430.0)
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("TinyDAW closed unexpectedly during your last session.")
                            .size(13.5)
                            .strong()
                            .color(Color32::from_rgb(255, 215, 110)),
                    );
                    ui.add_space(6.0);
                    let mut details = format!(
                        "Autosaved project: \"{}\" ({} audio asset(s))",
                        rec_info.project_name, rec_info.audio_clip_count
                    );
                    if rec_info.live_take_count > 0 {
                        details.push_str(&format!(
                            "\nUnfinished live recording take(s) rescued: {}",
                            rec_info.live_take_count
                        ));
                    }
                    ui.label(
                        RichText::new(details)
                            .size(12.0)
                            .color(Color32::from_rgb(210, 222, 238)),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Would you like to restore your project and all rescued audio?",
                        )
                        .size(11.5)
                        .color(Color32::from_rgb(168, 182, 202)),
                    );
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(make_mnemonic(
                                    "R",
                                    "estore Project & Audio",
                                    Color32::WHITE,
                                ))
                                .fill(Color32::from_rgb(35, 128, 76)),
                            )
                            .on_hover_text(
                                "Reopen full project timeline, tracks, Clip FX, automation, Clip List & rescued recordings (Shortcut: R / Enter)",
                            )
                            .clicked()
                        {
                            do_restore_all = true;
                        }
                        if ui
                            .add(egui::Button::new(make_mnemonic(
                                "C",
                                "ancel",
                                Color32::from_rgb(230, 236, 246),
                            )))
                            .on_hover_text("Discard recovery snapshot and start a fresh project (Shortcut: C / Esc)")
                            .clicked()
                        {
                            do_cancel = true;
                        }
                    });
                    ui.add_space(2.0);
                });

            if do_restore_all {
                self.restore_recovered_project_and_audio();
            } else if do_cancel {
                self.discard_recovery();
            }
        }
    }
}

/// Portable software-only preferences saved via File -> Save/Load Software Settings (.json).
/// Never includes projects, tracks, or audio files.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct TinyDawSettings {
    #[serde(default)]
    selected_output_dev: String,
    #[serde(default)]
    selected_input_dev: String,
    #[serde(default)]
    input_monitor: bool,
    #[serde(default = "default_settings_sr")]
    sample_rate: u32,
    #[serde(default = "default_settings_audition")]
    audition_secs: f32,
    #[serde(default = "default_settings_xfade")]
    micro_crossfade_ms: f32,
    #[serde(default = "default_settings_true")]
    auto_overlap_xfade: bool,
    #[serde(default)]
    record_mode: RecordMode,
    #[serde(default)]
    snap_enabled: bool,
    #[serde(default)]
    loop_enabled: bool,
    #[serde(default = "default_settings_norm")]
    normalize_target_db: f32,
    #[serde(default = "default_settings_scale")]
    ui_scale: f32,
    #[serde(default = "default_settings_true")]
    show_clip_list: bool,
    #[serde(default = "default_settings_true")]
    show_automation: bool,
    #[serde(default = "default_settings_true")]
    follow_playhead: bool,
    #[serde(default = "default_settings_true")]
    show_stereo_out: bool,
    #[serde(default)]
    stereo_out_minimized: bool,
    #[serde(default)]
    cliplist_backup_enabled: bool,
    #[serde(default)]
    export_options: ExportOptions,
    #[serde(default)]
    default_track_minimal_view: bool,
    #[serde(default)]
    track_minimal_views: Vec<bool>,
    #[serde(default)]
    track_syncs: Vec<bool>,
    #[serde(default)]
    track_heights: Vec<Option<f32>>,
    #[serde(default = "default_settings_vzoom")]
    vertical_zoom: f32,
    #[serde(default = "default_settings_spp")]
    samples_per_px: f64,
    #[serde(default)]
    window_pos: Option<[f32; 2]>,
    #[serde(default)]
    window_size: Option<[f32; 2]>,
    #[serde(default)]
    window_maximized: bool,
}

fn default_settings_vzoom() -> f32 {
    1.0
}

fn default_settings_spp() -> f64 {
    480.0
}

fn default_settings_sr() -> u32 {
    48000
}
fn default_settings_audition() -> f32 {
    2.0
}
fn default_settings_xfade() -> f32 {
    8.0
}
fn default_settings_true() -> bool {
    true
}
fn default_settings_norm() -> f32 {
    -3.0
}
fn default_settings_scale() -> f32 {
    1.0
}

fn install_modern_studio_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    // Load crisp native OS typography while keeping egui defaults as symbol fallback (⌘, ⌥, ⇧, ▶, ●, etc.)
    #[cfg(target_os = "macos")]
    {
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNS.ttf") {
            fonts
                .font_data
                .insert("studio_sans".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "studio_sans".to_owned());
        }
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNSMono.ttf") {
            fonts
                .font_data
                .insert("studio_mono".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "studio_mono".to_owned());
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
            fonts
                .font_data
                .insert("studio_sans".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "studio_sans".to_owned());
        }
        if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\consola.ttf") {
            fonts
                .font_data
                .insert("studio_mono".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "studio_mono".to_owned());
        }
    }

    #[cfg(target_os = "linux")]
    {
        for path in [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert("studio_sans".to_owned(), egui::FontData::from_owned(bytes));
                fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, "studio_sans".to_owned());
                break;
            }
        }
        for path in [
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        ] {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert("studio_mono".to_owned(), egui::FontData::from_owned(bytes));
                fonts
                    .families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .insert(0, "studio_mono".to_owned());
                break;
            }
        }
    }

    ctx.set_fonts(fonts);
}

fn apply_studio_dark_theme(ctx: &egui::Context) {
    // Permanently lock OBAE to Dark Studio mode on ALL OSes (prevents Windows Light Mode
    // from switching egui::Visuals to Visuals::light() with washed-out light-gray buttons!).
    ctx.options_mut(|o| {
        o.theme_preference = egui::ThemePreference::Dark;
    });
    ctx.set_theme(egui::Theme::Dark);

    let mut style = egui::Style::default();

    // Crisp, modern broadcast typography scale
    style.text_styles.insert(
        egui::TextStyle::Body,
        FontId::new(12.5, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        FontId::new(12.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        FontId::new(11.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        FontId::new(11.5, egui::FontFamily::Monospace),
    );
    style.spacing.button_padding = egui::vec2(7.0, 3.5);
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);

    // High-contrast elevated slate chrome vs pitch-dark obsidian waveform canvas
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(Color32::from_rgb(236, 241, 248));
    visuals.window_fill = Color32::from_rgb(27, 32, 41);
    visuals.window_stroke = Stroke::new(1.2_f32, Color32::from_rgb(64, 76, 96));
    visuals.window_rounding = Rounding::same(6.0);
    visuals.panel_fill = Color32::from_rgb(26, 31, 40);
    visuals.faint_bg_color = Color32::from_rgb(33, 39, 50);
    visuals.extreme_bg_color = Color32::from_rgb(9, 11, 15);

    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(28, 33, 42);
    visuals.widgets.noninteractive.weak_bg_fill = Color32::from_rgb(28, 33, 42);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(220, 228, 240));
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(52, 62, 78));

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(41, 48, 61);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(41, 48, 61);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(68, 80, 100));
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(236, 242, 250));
    visuals.widgets.inactive.rounding = Rounding::same(4.0);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(56, 67, 86);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(54, 65, 84);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(102, 128, 165));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.rounding = Rounding::same(4.0);

    visuals.widgets.active.bg_fill = Color32::from_rgb(64, 84, 115);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(64, 84, 115);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(125, 170, 230));
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.rounding = Rounding::same(4.0);

    visuals.widgets.open.bg_fill = Color32::from_rgb(52, 63, 82);
    visuals.widgets.open.weak_bg_fill = Color32::from_rgb(52, 63, 82);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(105, 148, 205));
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.open.rounding = Rounding::same(4.0);

    visuals.selection.bg_fill = Color32::from_rgb(36, 104, 176);
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    style.visuals = visuals;
    // Install identical studio dark theme for BOTH Dark and Light slots so OS theme
    // notifications on Windows can NEVER revert buttons or dropdowns to light gray!
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

// -----------------------------------------------------------------------------
// Clip List Backup Helpers (<OBAE_dir>/BACKUP/<d-m-y>/<random>.mp3)
// -----------------------------------------------------------------------------

/// Return the directory where `OBAE.app` (macOS) or `OBAE.exe` (Windows) lives.
fn app_base_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        #[cfg(target_os = "macos")]
        {
            // Inside `<dir>/OBAE.app/Contents/MacOS/obae` -> return `<dir>` right next to OBAE.app!
            if let Some(macos_dir) = exe.parent() {
                if macos_dir.file_name().and_then(|s| s.to_str()) == Some("MacOS") {
                    if let Some(contents_dir) = macos_dir.parent() {
                        if contents_dir.file_name().and_then(|s| s.to_str()) == Some("Contents") {
                            if let Some(app_bundle) = contents_dir.parent() {
                                if app_bundle
                                    .extension()
                                    .and_then(|s| s.to_str())
                                    .map(|s| s.eq_ignore_ascii_case("app"))
                                    .unwrap_or(false)
                                {
                                    if let Some(parent) = app_bundle.parent() {
                                        return parent.to_path_buf();
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(parent) = exe.parent() {
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Local calendar date formatted as `d-m-y` (e.g. `6-12-2026`).
fn local_date_dmy() -> String {
    #[cfg(unix)]
    unsafe {
        #[repr(C)]
        struct CTm {
            tm_sec: i32,
            tm_min: i32,
            tm_hour: i32,
            tm_mday: i32,
            tm_mon: i32,
            tm_year: i32,
            tm_wday: i32,
            tm_yday: i32,
            tm_isdst: i32,
            tm_gmtoff: isize,
            tm_zone: *const std::ffi::c_char,
        }
        extern "C" {
            fn time(t: *mut i64) -> i64;
            fn localtime_r(timep: *const i64, result: *mut CTm) -> *mut CTm;
        }
        let now = time(std::ptr::null_mut());
        let mut tm: CTm = std::mem::zeroed();
        if !localtime_r(&now, &mut tm).is_null() {
            return format!("{}-{}-{}", tm.tm_mday, tm.tm_mon + 1, tm.tm_year + 1900);
        }
    }

    #[cfg(windows)]
    unsafe {
        #[repr(C)]
        struct WinSystemTime {
            w_year: u16,
            w_month: u16,
            w_day_of_week: u16,
            w_day: u16,
            w_hour: u16,
            w_minute: u16,
            w_second: u16,
            w_milliseconds: u16,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLocalTime(lp_system_time: *mut WinSystemTime);
        }
        let mut st: WinSystemTime = std::mem::zeroed();
        GetLocalTime(&mut st);
        return format!("{}-{}-{}", st.w_day, st.w_month, st.w_year);
    }

    #[allow(unreachable_code)]
    "backup".to_string()
}

/// Ensure `<OBAE_dir>/BACKUP/<d-m-y>/` exists and return its path.
fn ensure_cliplist_backup_dir() -> Result<PathBuf, String> {
    let dir = app_base_dir().join("BACKUP").join(local_date_dmy());
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Cannot create backup folder {}: {}", dir.display(), e))?;
    Ok(dir)
}

/// Generate a collision-free random `.mp3` filename for Clip List backups.
fn random_backup_filename() -> String {
    use std::sync::atomic::AtomicU64;
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut z = nanos
        .wrapping_add(seq.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        ^ ((std::process::id() as u64) << 32);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z = z ^ (z >> 31);
    format!("clip_{:08x}.mp3", (z & 0xffff_ffff) as u32)
}

/// Fast non-blocking background backup: writes a compact 96 kbps MP3 with a random filename
/// into `<OBAE_dir>/BACKUP/<d-m-y>/`.
fn spawn_cliplist_backup(buffer: Arc<AudioBuffer>) {
    std::thread::spawn(move || {
        if let Ok(dir) = ensure_cliplist_backup_dir() {
            let path = dir.join(random_backup_filename());
            if let Err(e) = media::export_mp3(&path, &buffer, 96) {
                eprintln!("Clip List Backup MP3 write error: {}", e);
            }
        }
    });
}

/// On macOS, winit's default `Quit (⌘Q)` menu item invokes `NSApplication.terminate:`,
/// which exits immediately without firing `WindowEvent::CloseRequested`.
/// Rebinding that menu item's action to `performClose:` (targeted at the responder chain)
/// routes both `⌘Q` and `OBAE → Quit` through `windowShouldClose:` → `close_requested()`,
/// so our Unsaved Project Changes dialog catches `⌘Q`, `⌘W`, and clicking the red close button!
#[cfg(target_os = "macos")]
fn route_macos_quit_menu_to_window_close() {
    use std::ffi::{c_char, c_void};

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    unsafe {
        let msg_ptr: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_isize: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_ptr_isize: unsafe extern "C" fn(*mut c_void, *mut c_void, isize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_void_ptr: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as *const ());

        let ns_app_cls = objc_getClass(b"NSApplication\0".as_ptr() as *const c_char);
        if ns_app_cls.is_null() {
            return;
        }
        let app = msg_ptr(ns_app_cls, sel_registerName(b"sharedApplication\0".as_ptr() as *const c_char));
        if app.is_null() {
            return;
        }
        let main_menu = msg_ptr(app, sel_registerName(b"mainMenu\0".as_ptr() as *const c_char));
        if main_menu.is_null() {
            return;
        }
        let sel_count = sel_registerName(b"numberOfItems\0".as_ptr() as *const c_char);
        let sel_item_at = sel_registerName(b"itemAtIndex:\0".as_ptr() as *const c_char);
        let sel_submenu = sel_registerName(b"submenu\0".as_ptr() as *const c_char);
        let sel_action = sel_registerName(b"action\0".as_ptr() as *const c_char);
        let sel_set_action = sel_registerName(b"setAction:\0".as_ptr() as *const c_char);
        let sel_set_target = sel_registerName(b"setTarget:\0".as_ptr() as *const c_char);
        let sel_terminate = sel_registerName(b"terminate:\0".as_ptr() as *const c_char);
        let sel_perform_close = sel_registerName(b"performClose:\0".as_ptr() as *const c_char);

        if msg_isize(main_menu, sel_count) <= 0 {
            return;
        }
        let app_menu_item = msg_ptr_isize(main_menu, sel_item_at, 0);
        if app_menu_item.is_null() {
            return;
        }
        let app_submenu = msg_ptr(app_menu_item, sel_submenu);
        if app_submenu.is_null() {
            return;
        }
        let n = msg_isize(app_submenu, sel_count);
        for idx in 0..n {
            let item = msg_ptr_isize(app_submenu, sel_item_at, idx);
            if !item.is_null() && msg_ptr(item, sel_action) == sel_terminate {
                msg_void_ptr(item, sel_set_target, std::ptr::null_mut());
                msg_void_ptr(item, sel_set_action, sel_perform_close);
            }
        }
    }
}

// -----------------------------------------------------------------------------
// Crash Recovery Helpers (Session Lock, Background Autosave, Live Recording Spool)
// -----------------------------------------------------------------------------

fn recovery_root_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("TinyDAW")
                .join("recovery");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("TinyDAW").join("recovery");
        }
        if let Ok(roaming) = std::env::var("APPDATA") {
            return PathBuf::from(roaming).join("TinyDAW").join("recovery");
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("tinydaw").join("recovery");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("tinydaw")
                .join("recovery");
        }
    }
    std::env::temp_dir().join("TinyDAW_recovery")
}

fn recovery_lock_path() -> PathBuf {
    recovery_root_dir().join("session.lock")
}

fn recovery_autosave_dir() -> PathBuf {
    recovery_root_dir().join("autosave")
}

fn recovery_live_takes_dir() -> PathBuf {
    recovery_root_dir().join("live_takes")
}

fn write_session_lock() {
    let root = recovery_root_dir();
    let _ = std::fs::create_dir_all(&root);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = std::fs::write(
        recovery_lock_path(),
        format!("pid={}\nts={}\n", std::process::id(), stamp),
    );
}

fn clear_live_takes_dir() {
    let _ = std::fs::remove_dir_all(recovery_live_takes_dir());
}

fn clear_recovery_data_only() {
    let _ = std::fs::remove_dir_all(recovery_autosave_dir());
    let _ = std::fs::remove_dir_all(recovery_live_takes_dir());
}

fn clear_recovery_artifacts() {
    let _ = std::fs::remove_file(recovery_lock_path());
    clear_recovery_data_only();
}

fn count_live_takes_in_dir(dir: &std::path::Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .map(|x| x.eq_ignore_ascii_case("json"))
                .unwrap_or(false)
                && p.with_extension("l.f32")
                    .metadata()
                    .map(|m| m.len() >= 4)
                    .unwrap_or(false)
        })
        .count()
}

fn detect_pending_recovery() -> Option<PendingRecoveryInfo> {
    if !recovery_lock_path().is_file() {
        return None;
    }
    let autosave_dir = recovery_autosave_dir();
    let live_dir = recovery_live_takes_dir();
    let peek = Project::peek_recovery_info(&autosave_dir);
    let live_take_count = count_live_takes_in_dir(&live_dir);

    let wav_count = std::fs::read_dir(autosave_dir.join("media"))
        .ok()
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| {
                    e.path()
                        .extension()
                        .and_then(|x| x.to_str())
                        .map(|x| x.eq_ignore_ascii_case("wav"))
                        .unwrap_or(false)
                })
                .count()
        })
        .unwrap_or(0);

    let has_project_snapshot = peek.is_some();
    if !has_project_snapshot && wav_count == 0 && live_take_count == 0 {
        return None;
    }

    let (project_name, snap_audio_cnt) =
        peek.unwrap_or_else(|| ("Untitled".to_string(), wav_count));
    Some(PendingRecoveryInfo {
        project_name,
        audio_clip_count: snap_audio_cnt.max(wav_count),
        live_take_count,
    })
}

fn append_f32_slice(path: &std::path::Path, samples: &[f32]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for &s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    file.write_all(&bytes)
}

fn read_f32_file(path: &std::path::Path) -> Option<Vec<f32>> {
    let bytes = std::fs::read(path).ok()?;
    let n = bytes.len() / 4;
    if n == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for chunk in bytes[..n * 4].chunks_exact(4) {
        out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Some(out)
}

fn flush_active_recording_to_dir(rec: &mut ActiveRecording, dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    for tr in &mut rec.tracks {
        let total = tr.raw_l.len();
        if total <= tr.flushed_samples {
            continue;
        }
        let l_path = dir.join(format!("take_t{}.l.f32", tr.track_idx));
        let _ = append_f32_slice(&l_path, &tr.raw_l[tr.flushed_samples..total]);
        if tr.is_stereo && tr.raw_r.len() >= total {
            let r_path = dir.join(format!("take_t{}.r.f32", tr.track_idx));
            let _ = append_f32_slice(&r_path, &tr.raw_r[tr.flushed_samples..total]);
        }
        let meta = LiveTakeMeta {
            track_idx: tr.track_idx,
            start_sample: rec.start_sample,
            input_sr: tr.input_sr,
            is_stereo: tr.is_stereo,
            is_loopback: tr.is_loopback,
            mode: rec.mode,
        };
        if let Ok(json) = serde_json::to_string(&meta) {
            let meta_path = dir.join(format!("take_t{}.json", tr.track_idx));
            let _ = std::fs::write(meta_path, json);
        }
        tr.flushed_samples = total;
    }
}

fn flush_active_recording_to_disk(rec: &mut ActiveRecording) {
    flush_active_recording_to_dir(rec, &recovery_live_takes_dir());
}

fn load_rescued_live_takes(
    dir: &std::path::Path,
    target_sr: u32,
    start_id: u64,
) -> Vec<(LiveTakeMeta, Arc<AudioBuffer>)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut meta_paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .map(|x| x.eq_ignore_ascii_case("json"))
                .unwrap_or(false)
        })
        .collect();
    meta_paths.sort();

    let mut out = Vec::new();
    let mut next_id = start_id;
    for mp in meta_paths {
        let Ok(text) = std::fs::read_to_string(&mp) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<LiveTakeMeta>(&text) else {
            continue;
        };
        let Some(raw_l) = read_f32_file(&mp.with_extension("l.f32")) else {
            continue;
        };
        let raw_r = if meta.is_stereo {
            read_f32_file(&mp.with_extension("r.f32")).map(|mut r| {
                r.resize(raw_l.len(), 0.0);
                r
            })
        } else {
            None
        };
        let (final_l, final_r) = if meta.input_sr != target_sr && meta.input_sr > 0 {
            match media::resample_audio(raw_l.clone(), raw_r.clone(), meta.input_sr, target_sr) {
                Ok((rl, rr)) => (rl, rr),
                Err(_) => (raw_l, raw_r),
            }
        } else {
            (raw_l, raw_r)
        };
        if final_l.is_empty() {
            continue;
        }
        let ch_tag = if meta.is_loopback {
            "LB"
        } else if final_r.is_some() {
            "ST"
        } else {
            "MO"
        };
        let name = format!("Recovered Rec T{} ({})", meta.track_idx + 1, ch_tag);
        let buf = Arc::new(AudioBuffer::new(next_id, name, target_sr, final_l, final_r));
        next_id += 1;
        out.push((meta, buf));
    }
    out
}

/// Keep every live recording track (hardware mic, interface channels, and system loopback)
/// tightly synchronized to the master Playhead clock so multiple tracks never drift apart
/// even when macOS/VoIP briefly pauses or reconfigures one audio stream mid-recording:
/// - Normal audio buffer jitter (< 90 ms) is never touched (zero clicks or gaps).
/// - If a stream falls behind the Playhead by > 90 ms (e.g. CoreAudio mic stall when a call
///   connects), pads the exact missing gap with silence up to `expected - 15 ms`.
/// - If a stream runs ahead of the Playhead by > 90 ms (e.g. output clock hiccup while a
///   secondary clock kept pushing), trims ONLY trailing near-silence frames (peak < 0.002)
///   down to `expected`, never chopping real speech and never trimming below `min_len`.
fn sync_recording_track_to_playhead(
    raw_l: &mut Vec<f32>,
    raw_r: &mut Vec<f32>,
    expected_samples: usize,
    track_sr: u32,
    min_len: usize,
) {
    let sr = track_sr.max(1) as usize;
    let tol = ((sr * 90) / 1000).max(512);
    let margin = ((sr * 15) / 1000).max(128);
    let len = raw_l.len();

    if len + tol < expected_samples {
        let target = expected_samples.saturating_sub(margin);
        if target > len {
            let pad = target - len;
            raw_l.resize(len + pad, 0.0);
            raw_r.resize(raw_r.len().max(len) + pad, 0.0);
        }
    } else if len > expected_samples + tol {
        let floor_len = expected_samples.max(min_len);
        if len > floor_len {
            let mut keep = len;
            while keep > floor_len {
                let sl = raw_l[keep - 1].abs();
                let sr_v = raw_r.get(keep - 1).copied().unwrap_or(0.0).abs();
                if sl.max(sr_v) >= 0.002 {
                    break;
                }
                keep -= 1;
            }
            if keep < len {
                raw_l.truncate(keep);
                if raw_r.len() > keep {
                    raw_r.truncate(keep);
                }
            }
        }
    }
}

#[cfg(test)]
mod backup_tests {
    use super::*;

    #[test]
    fn test_local_date_dmy_and_random_backup_filename() {
        let dmy = local_date_dmy();
        let parts: Vec<&str> = dmy.split('-').collect();
        assert_eq!(parts.len(), 3, "Expected d-m-y date, got {}", dmy);
        let d: u32 = parts[0].parse().expect("day");
        let m: u32 = parts[1].parse().expect("month");
        let y: u32 = parts[2].parse().expect("year");
        assert!((1..=31).contains(&d));
        assert!((1..=12).contains(&m));
        assert!(y >= 2024);

        let f1 = random_backup_filename();
        let f2 = random_backup_filename();
        assert!(f1.ends_with(".mp3"));
        assert!(f2.ends_with(".mp3"));
        assert_ne!(f1, f2);
    }

    #[test]
    fn test_live_recording_crash_spool_and_rescue() {
        let tmp = std::env::temp_dir().join("tinydaw_live_take_rescue_test");
        let _ = std::fs::remove_dir_all(&tmp);

        let mut rec = ActiveRecording {
            mode: RecordMode::Overwrite,
            tracks: vec![ActiveTrackRec {
                track_idx: 1,
                is_stereo: true,
                is_loopback: true,
                input_sr: 48000,
                raw_l: vec![0.25, 0.5, -0.5],
                raw_r: vec![-0.25, -0.5, 0.5],
                flushed_samples: 0,
            }],
            punched_in: true,
            start_sample: 9600,
            last_flush: Instant::now(),
        };
        // Flush first chunk, then append second chunk and flush again (incremental append!)
        flush_active_recording_to_dir(&mut rec, &tmp);
        rec.tracks[0].raw_l.extend_from_slice(&[0.75, -0.75]);
        rec.tracks[0].raw_r.extend_from_slice(&[0.1, -0.1]);
        flush_active_recording_to_dir(&mut rec, &tmp);
        assert_eq!(rec.tracks[0].flushed_samples, 5);
        assert_eq!(count_live_takes_in_dir(&tmp), 1);

        let rescued = load_rescued_live_takes(&tmp, 48000, 100);
        assert_eq!(rescued.len(), 1);
        let (meta, buf) = &rescued[0];
        assert_eq!(meta.track_idx, 1);
        assert_eq!(meta.start_sample, 9600);
        assert_eq!(buf.len(), 5);
        assert!((buf.left[3] - 0.75).abs() < 1e-6);
        assert!((buf.right.as_ref().unwrap()[4] - (-0.1)).abs() < 1e-6);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_software_settings_full_roundtrip_minimal_view_and_window_geometry() {
        let cfg = TinyDawSettings {
            selected_output_dev: "Studio Out".to_string(),
            selected_input_dev: "Studio In".to_string(),
            input_monitor: true,
            sample_rate: 48000,
            audition_secs: 2.5,
            micro_crossfade_ms: 12.0,
            auto_overlap_xfade: true,
            record_mode: RecordMode::Insert,
            snap_enabled: true,
            loop_enabled: true,
            normalize_target_db: -3.0,
            ui_scale: 1.25,
            show_clip_list: false,
            show_automation: true,
            follow_playhead: false,
            show_stereo_out: true,
            stereo_out_minimized: true,
            cliplist_backup_enabled: true,
            export_options: ExportOptions::default(),
            default_track_minimal_view: true,
            track_minimal_views: vec![true, false, true],
            track_syncs: vec![true, true, false],
            track_heights: vec![Some(140.0), None, Some(180.0)],
            vertical_zoom: 1.5,
            samples_per_px: 320.0,
            window_pos: Some([120.0, 80.0]),
            window_size: Some([1680.0, 960.0]),
            window_maximized: false,
        };
        let json = serde_json::to_string_pretty(&cfg).expect("serialize settings");
        let parsed: TinyDawSettings = serde_json::from_str(&json).expect("deserialize settings");
        assert!(parsed.default_track_minimal_view);
        assert_eq!(parsed.track_minimal_views, vec![true, false, true]);
        assert_eq!(parsed.track_syncs, vec![true, true, false]);
        assert_eq!(parsed.track_heights, vec![Some(140.0), None, Some(180.0)]);
        assert!((parsed.vertical_zoom - 1.5).abs() < 1e-5);
        assert!((parsed.samples_per_px - 320.0).abs() < 1e-5);
        assert_eq!(parsed.window_pos, Some([120.0, 80.0]));
        assert_eq!(parsed.window_size, Some([1680.0, 960.0]));
        assert!(!parsed.window_maximized);
    }

    #[test]
    fn test_multi_track_recording_playhead_sync_pads_lag_and_trims_silent_lead() {
        let sr = 48_000_u32;

        // 1) Normal jitter (< 90 ms) is untouched
        let mut l = vec![0.25_f32; 46_000];
        let mut r = vec![0.25_f32; 46_000];
        sync_recording_track_to_playhead(&mut l, &mut r, 48_000, sr, 0);
        assert_eq!(l.len(), 46_000);

        // 2) Stream stall (> 90 ms lag, e.g. 350 ms mic freeze on FaceTime/WhatsApp connect)
        //    is padded with silence right up to expected - 15 ms
        let mut l2 = vec![0.25_f32; 31_200]; // 650 ms captured
        let mut r2 = vec![0.25_f32; 31_200];
        sync_recording_track_to_playhead(&mut l2, &mut r2, 48_000, sr, 0); // 1000 ms playhead
        assert_eq!(l2.len(), 48_000 - 720);
        assert_eq!(r2.len(), 48_000 - 720);
        assert_eq!(l2[31_200], 0.0);

        // 3) Silent lead (> 90 ms ahead) trims trailing silence cleanly back to expected
        let mut l3 = vec![0.5_f32; 45_000];
        l3.resize(60_000, 0.0); // 15_000 trailing silent frames ahead of playhead
        let mut r3 = l3.clone();
        sync_recording_track_to_playhead(&mut l3, &mut r3, 48_000, sr, 46_000);
        assert_eq!(l3.len(), 48_000);
        assert_eq!(r3.len(), 48_000);

        // 4) Active speech ahead of playhead is NEVER chopped
        let mut l4 = vec![0.5_f32; 60_000];
        let mut r4 = vec![0.5_f32; 60_000];
        sync_recording_track_to_playhead(&mut l4, &mut r4, 48_000, sr, 0);
        assert_eq!(l4.len(), 60_000);
    }
}
