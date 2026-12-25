use crate::audio::{format_input_mono_label, format_input_stereo_label};
use crate::model::project::{MonoSource, Project};
use crate::model::{
    db_to_linear, eval_fade_curve, format_timecode_parts, AudioBuffer, MAX_DB, MAX_TRACKS, MIN_DB,
};
use crate::ui::{KEY_DEL, MOD_ALT, MOD_PRIMARY};
use egui::{Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Shape, Stroke, Ui, Vec2};
use std::sync::Arc;

pub const TRACK_HEADER_WIDTH: f32 = 196.0;
pub const TRACK_DEFAULT_MIN_HEIGHT: f32 = 180.0; // Guarantees all 7 track control rows (incl. VOL, PAN & RVB/DLY) stay visible
pub const TRACK_MINIMAL_HEIGHT: f32 = 104.0;     // Compact height for Minimal View (Name, R/M/S, Input, VOL)
pub const TRACK_MANUAL_MIN_HEIGHT: f32 = 76.0;   // Users can still manually shrink tracks smaller if desired
pub const RULER_HEIGHT: f32 = 24.0;
pub const MARKER_LANE_HEIGHT: f32 = 20.0;
pub const MINIMAP_HEIGHT: f32 = 48.0;
pub const MINIMAP_MINIMIZED_HEIGHT: f32 = 24.0;

#[derive(Clone, Debug)]
pub enum TimelineAction {
    Seek(u64),
    GraphChanged,
    RoutingChanged,
    AddTrack,
    RemoveTrack(usize),
    RemoveSelectedTracks,
    OpenEq(usize),
    ToggleEq(usize),
    OpenComp(usize),
    ToggleComp(usize),
    OpenSlm(usize),
    ToggleSlm(usize),
    OpenLim(usize),
    ToggleLim(usize),
    OpenReverb(usize),
    ToggleReverb(usize),
    OpenDelay(usize),
    ToggleDelay(usize),
    OpenMasterEq,
    OpenMasterComp,
    OpenMasterLimiter,
    MakeTrackMono {
        track_idx: usize,
        source: MonoSource,
    },
    MakeClipMono {
        track_idx: usize,
        clip_id: u64,
        source: MonoSource,
    },
    RippleDelete,
    SplitClipAtPlayhead,
    Erase,
    CropBoth,
    Cut,
    Copy,
    Paste,
    ClearTrack(usize),
    DuplicateClip {
        track_idx: usize,
        clip_id: u64,
    },
    ToggleMuteClip {
        track_idx: usize,
        clip_id: u64,
    },
    OpenClipFx {
        track_idx: usize,
        clip_id: u64,
    },
    ToggleClipFx {
        track_idx: usize,
        clip_id: u64,
    },
    ExportClipReversedToClipList {
        track_idx: usize,
        clip_id: u64,
    },
    OverrideClipMono {
        track_idx: usize,
        clip_id: u64,
        use_right: bool,
    },
    ImportAudioAt {
        track_idx: usize,
        sample: u64,
    },
    GroupSelectedClips(Vec<(usize, u64)>),
    RemoveFromClipGroup {
        track_idx: usize,
        clip_id: u64,
    },
    UngroupClipGroup(u64),
    DeleteClipOrGroup {
        track_idx: usize,
        clip_id: u64,
    },
    DeleteSelectedClips(Vec<(usize, u64)>),
    InsertSilence(f64),
    FadeIn,
    FadeOut,
    GainDelta(f32),
    OpenNormalizeDialog,
    AddMarkerAt(u64),
    DeleteAllMarkers,
    CopySelectionToClipList,
    CopyInvertedToClipList,
    DropClipListItem {
        clip_list_id: u64,
        track_idx: usize,
        sample: u64,
    },
    DropClipListItemNewTrack {
        clip_list_id: u64,
        sample: u64,
    },
    DropExternalFiles {
        paths: Vec<std::path::PathBuf>,
        track_idx: usize,
        sample: u64,
    },
    DropExternalFilesNewTrack {
        paths: Vec<std::path::PathBuf>,
        sample: u64,
    },
    AutoPointsCopied(usize),
    AutoPointsPasted {
        track_idx: usize,
        count: usize,
        sample: u64,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum DragMode {
    None,
    ScrubPlayhead,
    SelectRange {
        anchor_sample: u64,
        anchor_track: usize,
    },
    MoveStartCursor,
    MoveEndCursor,
    MoveAutoPoint { track: usize, point_idx: usize },
    MoveAutoPointsGroup {
        track: usize,
        anchor_sample: i64,
        anchor_db: f32,
    },
    BoxSelectAuto {
        track: usize,
        start_pos: Pos2,
        cur_pos: Pos2,
    },
    MoveMarker { marker_id: u64 },
    MoveClips {
        /// Track canvas that owns `resp.dragged()` — never mutates mid-drag so cross-track dragging never freezes!
        origin_track: usize,
        anchor_track: usize,
        anchor_sample: i64,
        primary_clip_id: u64,
        sync_selection: bool,
        is_duplicate_drag: bool,
        started_on_header: bool,
    },
    MoveWholeTrack {
        track_idx: usize,
        last_sample: i64,
    },
    ResizeTrackHeight {
        track_idx: usize,
        start_y: f32,
        start_height: f32,
    },
    FadeInLength {
        track: usize,
        clip_id: u64,
    },
    FadeOutLength {
        track: usize,
        clip_id: u64,
    },
    FadeInCurve {
        track: usize,
        clip_id: u64,
        start_y: f32,
        start_curve: f32,
    },
    FadeOutCurve {
        track: usize,
        clip_id: u64,
        start_y: f32,
        start_curve: f32,
    },
    TrimClipStart {
        track: usize,
        clip_id: u64,
    },
    TrimClipEnd {
        track: usize,
        clip_id: u64,
    },
    PanMinimap,
}

pub struct LiveRecPreview<'a> {
    pub track_idx: usize,
    pub start_sample: u64,
    pub input_sr: u32,
    pub samples: &'a [f32],
}

pub struct TimelineState {
    pub view_start_sample: f64,
    pub samples_per_px: f64,
    pub vertical_zoom: f32,
    pub show_automation: bool,
    pub follow_playhead: bool,
    /// View menu toggle to show/hide the entire bottom STEREO OUT + minimap strip.
    pub show_stereo_out: bool,
    /// When true, collapses the bottom STEREO OUT + minimap strip to a single compact 24px row.
    pub stereo_out_minimized: bool,
    /// Deferred seek while playing so double-clicking to add a volume dot NEVER jumps the Playhead!
    pending_play_seek: Option<(u64, f64)>,
    drag_mode: DragMode,
    undo_pushed_for_drag: bool,
    pub selected_clip: Option<(usize, u64)>,
    /// Multi-clip selection across tracks (Option/Alt+Click or clicking a Clip Group).
    pub selected_clips: Vec<(usize, u64)>,
    /// Snapshot of clips currently being dragged: `(clip_id, orig_track, cur_track, orig_start)`.
    clip_drag_items: Vec<(u64, usize, usize, u64)>,
    /// Locked clip target captured at the exact moment the user right-clicks a track canvas,
    /// so moving the mouse over the popup menu never changes or drops the right-clicked clip!
    context_menu_clip: Option<(usize, u64)>,
    /// Locked timeline sample captured on right-click in a track canvas (for Import Audio Here).
    context_menu_track_sample: Option<u64>,
    /// Locked timeline sample captured on right-click in the markers lane.
    context_menu_marker_sample: Option<u64>,
    /// Inline track rename state (double-click track name or Right-Click -> Rename Track).
    pub renaming_track: Option<usize>,
    pub rename_track_buf: String,
    rename_track_just_opened: bool,
    /// Selected automation points on a single track: (track_idx, Vec<point_idx>) via Cmd/Ctrl+Drag marquee.
    pub selected_auto_points: Option<(usize, Vec<usize>)>,
    /// Copied automation points as relative `(offset_from_first_sample, db)` pairs for Paste Automation.
    pub auto_clipboard: Vec<(u64, f32)>,
    /// Snapshot of selected points' original (point_idx, sample, db) when group-dragging.
    auto_group_drag_orig: Vec<(usize, u64, f32)>,
    pub dragging_clip_list_id: Option<u64>,
    pub last_tracks_rect: Rect,
    /// Per-track custom heights (None = auto-fit evenly in viewport).
    pub track_heights: Vec<Option<f32>>,
    pub vertical_scroll_y: f32,
    /// Prevents a consumed instant Ctrl/Alt+dot click from triggering drag/click/context-menu until release.
    auto_mod_click_consumed: bool,
    /// Suppresses the track canvas context menu until mouse release (e.g. macOS Ctrl+Click on dot or right-click FX toggle).
    suppress_context_menu: bool,
}

impl Default for TimelineState {
    fn default() -> Self {
        Self {
            view_start_sample: 0.0,
            samples_per_px: 480.0, // ~10ms/px at 48kHz (~10s across 1000px)
            vertical_zoom: 1.0,
            show_automation: true,
            follow_playhead: true,
            show_stereo_out: true,
            stereo_out_minimized: false,
            pending_play_seek: None,
            drag_mode: DragMode::None,
            undo_pushed_for_drag: false,
            selected_clip: None,
            selected_clips: Vec::new(),
            clip_drag_items: Vec::new(),
            context_menu_clip: None,
            context_menu_track_sample: None,
            context_menu_marker_sample: None,
            renaming_track: None,
            rename_track_buf: String::new(),
            rename_track_just_opened: false,
            selected_auto_points: None,
            auto_clipboard: Vec::new(),
            auto_group_drag_orig: Vec::new(),
            dragging_clip_list_id: None,
            last_tracks_rect: Rect::NOTHING,
            track_heights: Vec::new(),
            vertical_scroll_y: 0.0,
            auto_mod_click_consumed: false,
            suppress_context_menu: false,
        }
    }
}

impl TimelineState {
    pub fn reset_track_heights(&mut self) {
        self.track_heights.clear();
        self.vertical_scroll_y = 0.0;
    }

    /// Re-fit track heights and scroll down to the newly added bottom track so it is immediately visible.
    pub fn focus_new_track_view(&mut self) {
        self.track_heights.clear();
        self.vertical_scroll_y = f32::MAX;
    }

    /// Keep `selected_clip` and `selected_clips` synced with clips that still exist in `project`.
    pub fn sanitize_selected_clips(&mut self, project: &Project) {
        self.selected_clips.retain(|&(ti, cid)| {
            ti < project.tracks.len() && project.tracks[ti].clips.iter().any(|c| c.id == cid)
        });
        if let Some((ti, cid)) = self.selected_clip {
            if ti >= project.tracks.len() || !project.tracks[ti].clips.iter().any(|c| c.id == cid) {
                self.selected_clip = self.selected_clips.first().copied();
            }
        }
    }

    /// Delete all currently selected automation points (from Cmd/Ctrl+Drag marquee) in 1 Undo step.
    pub fn delete_selected_auto_points(&mut self, project: &mut Project) -> usize {
        let Some((t_idx, mut idxs)) = self.selected_auto_points.take() else {
            return 0;
        };
        if t_idx >= project.tracks.len() || idxs.is_empty() {
            return 0;
        }
        idxs.sort_unstable();
        idxs.dedup();
        let valid: Vec<usize> = idxs
            .into_iter()
            .filter(|&i| i < project.tracks[t_idx].automation.points.len())
            .collect();
        if valid.is_empty() {
            return 0;
        }
        project.push_undo();
        for i in valid.iter().rev() {
            project.tracks[t_idx].automation.remove_point_index(*i);
        }
        valid.len()
    }

    /// Copy currently selected automation points into `auto_clipboard` as relative offsets from the first point.
    pub fn copy_selected_auto_points(&mut self, project: &Project) -> usize {
        let Some((t_idx, ref idxs)) = self.selected_auto_points else {
            return 0;
        };
        if t_idx >= project.tracks.len() || idxs.is_empty() {
            return 0;
        }
        let pts = &project.tracks[t_idx].automation.points;
        let mut chosen: Vec<(u64, f32)> = idxs
            .iter()
            .filter_map(|&i| pts.get(i).map(|p| (p.sample, p.db)))
            .collect();
        if chosen.is_empty() {
            return 0;
        }
        chosen.sort_by_key(|&(s, _)| s);
        chosen.dedup_by_key(|(s, _)| *s);
        let base = chosen[0].0;
        self.auto_clipboard = chosen
            .into_iter()
            .map(|(s, db)| (s.saturating_sub(base), db))
            .collect();
        self.auto_clipboard.len()
    }

    /// Paste `auto_clipboard` points onto `track_idx` starting at `at_sample` in a single Undo step.
    pub fn paste_auto_points(
        &mut self,
        project: &mut Project,
        track_idx: usize,
        at_sample: u64,
    ) -> usize {
        if self.auto_clipboard.is_empty() || track_idx >= project.tracks.len() {
            return 0;
        }
        project.push_undo();
        let mut pasted_samples = Vec::with_capacity(self.auto_clipboard.len());
        for &(rel, db) in &self.auto_clipboard {
            let s = at_sample.saturating_add(rel);
            project.tracks[track_idx].automation.set_point(s, db);
            pasted_samples.push(s);
        }
        let new_idxs: Vec<usize> = project.tracks[track_idx]
            .automation
            .points
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                if pasted_samples.contains(&p.sample) {
                    Some(i)
                } else {
                    None
                }
            })
            .collect();
        if !new_idxs.is_empty() {
            self.selected_auto_points = Some((track_idx, new_idxs));
        }
        pasted_samples.len()
    }

    pub fn resolve_track_heights(&mut self, tracks: &[crate::model::Track], avail_h: f32) -> Vec<f32> {
        let n = tracks.len().max(1);
        if self.track_heights.len() != n {
            self.track_heights.resize(n, None);
        }
        let even_h = avail_h / n as f32;
        self.track_heights
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let min_default = if tracks.get(i).map(|t| t.minimal_view).unwrap_or(false) {
                    TRACK_MINIMAL_HEIGHT
                } else {
                    TRACK_DEFAULT_MIN_HEIGHT
                };
                let default_h = even_h.clamp(min_default, 520.0);
                h.unwrap_or(default_h).clamp(TRACK_MANUAL_MIN_HEIGHT, 560.0)
            })
            .collect()
    }

    pub fn zoom_tracks_vertically(&mut self, tracks: &[crate::model::Track], avail_h: f32, factor: f32) {
        let current = self.resolve_track_heights(tracks, avail_h);
        self.track_heights = current
            .into_iter()
            .map(|h| Some((h * factor).clamp(TRACK_MANUAL_MIN_HEIGHT, 560.0)))
            .collect();
    }
    pub fn zoom_around(&mut self, center_sample: u64, factor: f64, viewport_width: f32) {
        let w = viewport_width.max(200.0) as f64;
        let old_spp = self.samples_per_px;
        let new_spp = (old_spp * factor).clamp(0.05, 500_000.0);
        let center_px = ((center_sample as f64 - self.view_start_sample) / old_spp)
            .clamp(0.0, w);
        self.samples_per_px = new_spp;
        self.view_start_sample = (center_sample as f64 - center_px * new_spp).max(0.0);
    }

    pub fn zoom_to_selection(&mut self, start: u64, end: u64, viewport_width: f32) {
        let w = viewport_width.max(200.0) as f64;
        let span = end.saturating_sub(start).max(256) as f64;
        let pad = span * 0.1;
        self.samples_per_px = ((span + pad * 2.0) / w).clamp(0.05, 500_000.0);
        self.view_start_sample = (start as f64 - pad).max(0.0);
    }

    pub fn zoom_full_out(&mut self, total_samples: u64, viewport_width: f32) {
        let w = viewport_width.max(200.0) as f64;
        let span = (total_samples.max(48000 * 5)) as f64 * 1.05;
        self.view_start_sample = 0.0;
        self.samples_per_px = (span / w).clamp(0.05, 500_000.0);
    }

    pub fn ensure_visible(&mut self, sample: u64, viewport_width: f32) {
        let w = viewport_width.max(200.0) as f64;
        let view_end = self.view_start_sample + w * self.samples_per_px;
        let s = sample as f64;
        if s < self.view_start_sample {
            self.view_start_sample = (s - w * self.samples_per_px * 0.1).max(0.0);
        } else if s > view_end - w * self.samples_per_px * 0.05 {
            self.view_start_sample = (s - w * self.samples_per_px * 0.15).max(0.0);
        }
    }

    /// Logic Pro-style smooth Follow Playhead ("Catch / Scroll in Play"):
    /// - During recording (and playback), once the playhead reaches ~80% of the viewport width,
    ///   smoothly rolls the timeline continuously in lockstep with the playhead ("drives" at the right edge).
    /// - If playhead wraps left of the viewport (e.g. LOOP), snaps cleanly back so it stays visible.
    pub fn follow_playhead_live(&mut self, playhead: u64, viewport_width: f32, is_recording: bool) {
        let w = viewport_width.max(200.0) as f64;
        let view_span = w * self.samples_per_px;
        let s = playhead as f64;
        let drive_ratio = 0.80;
        if is_recording {
            if s < self.view_start_sample || s > self.view_start_sample + view_span * drive_ratio {
                self.view_start_sample = (s - view_span * drive_ratio).max(0.0);
            }
        } else if s < self.view_start_sample {
            self.view_start_sample = (s - view_span * 0.15).max(0.0);
        } else if s > self.view_start_sample + view_span * drive_ratio {
            self.view_start_sample = (s - view_span * drive_ratio).max(0.0);
        }
    }

    /// Immediately bring the live playhead into view when the user toggles Follow Playhead ON
    /// (via `` ` `` or the toolbar `FOLLOW` button).
    pub fn snap_follow_to_playhead(
        &mut self,
        playhead: u64,
        viewport_width: f32,
        is_recording: bool,
    ) {
        let w = viewport_width.max(200.0) as f64;
        let view_span = w * self.samples_per_px;
        let s = playhead as f64;
        if is_recording {
            // Jump right to the active end of the recording (~80% from left) so the red waveform
            // leads up to the playhead and rolls smoothly forward.
            self.view_start_sample = (s - view_span * 0.80).max(0.0);
        } else if s < self.view_start_sample + view_span * 0.05
            || s > self.view_start_sample + view_span * 0.85
        {
            self.view_start_sample = (s - view_span * 0.25).max(0.0);
        }
    }

    #[inline]
    pub fn sample_to_x(&self, sample: u64, left_x: f32) -> f32 {
        left_x + ((sample as f64 - self.view_start_sample) / self.samples_per_px) as f32
    }

    #[inline]
    pub fn x_to_sample(&self, x: f32, left_x: f32) -> u64 {
        let s = self.view_start_sample + ((x - left_x) as f64) * self.samples_per_px;
        s.max(0.0).round() as u64
    }
}

#[inline]
fn snap_near_track_start(sample: u64, sample_rate: u32) -> u64 {
    let threshold = ((sample_rate.max(1) as f64) * 0.2).round() as u64;
    if sample <= threshold {
        0
    } else {
        sample
    }
}

/// Draw a subtle semi-transparent dashed horizontal center symmetry axis (`simetrala`)
/// across the middle of the track & right through the middle of clip waveforms.
fn draw_dashed_center_axis(
    p: &egui::Painter,
    left: f32,
    right: f32,
    mid_y: f32,
    clips: &[(u64, Rect, Rect, u64, u64)],
) {
    const DASH: f32 = 6.0;
    const GAP: f32 = 5.0;
    const STEP: f32 = DASH + GAP;

    let empty_stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(150, 168, 195, 58));
    let wave_stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(14, 20, 30, 138));

    let mut x = left;
    while x < right {
        let x_end = (x + DASH).min(right);
        let seg_mid = 0.5 * (x + x_end);
        let over_clip = clips
            .iter()
            .any(|(_, _, clip_r, _, _)| seg_mid >= clip_r.left() && seg_mid <= clip_r.right());
        p.line_segment(
            [Pos2::new(x, mid_y), Pos2::new(x_end, mid_y)],
            if over_clip { wave_stroke } else { empty_stroke },
        );
        x += STEP;
    }
}

#[inline]
fn db_to_y(db: f32, rect: Rect) -> f32 {
    let top = rect.top() + 18.0; // leave 16px clip header bar
    let bottom = rect.bottom() - 4.0;
    let t = ((db - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0);
    bottom - t * (bottom - top)
}

#[inline]
fn y_to_db(y: f32, rect: Rect) -> f32 {
    let top = rect.top() + 18.0;
    let bottom = rect.bottom() - 4.0;
    let t = ((bottom - y) / (bottom - top).max(1.0)).clamp(0.0, 1.0);
    (MIN_DB + t * (MAX_DB - MIN_DB)).clamp(MIN_DB, MAX_DB)
}

pub fn draw_timeline(
    ui: &mut Ui,
    project: &mut Project,
    state: &mut TimelineState,
    is_playing_or_rec: bool,
    is_recording: bool,
    live_recs: &[LiveRecPreview<'_>],
    input_channel_count: usize,
    input_channel_names: &[String],
) -> Vec<TimelineAction> {
    let mut actions = Vec::new();
    state.sanitize_selected_clips(project);
    let is_playing = is_playing_or_rec && !is_recording;

    // Resolve deferred Play-mode single-click seek (cancelled immediately if user double-clicked to add a dot!)
    if !is_playing {
        state.pending_play_seek = None;
    } else if let Some((target_s, due_time)) = state.pending_play_seek {
        let now = ui.input(|i| i.time);
        if now >= due_time {
            state.pending_play_seek = None;
            project.playhead = target_s;
            actions.push(TimelineAction::Seek(target_s));
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(25));
        }
    }

    let avail = ui.available_rect_before_wrap();
    let total_w = avail.width().max(400.0);
    let total_h = avail.height().max(260.0);
    let wave_w = (total_w - TRACK_HEADER_WIDTH).max(200.0);

    let num_tracks = project.tracks.len().max(1);
    let bottom_bar_h = if !state.show_stereo_out {
        0.0
    } else if state.stereo_out_minimized {
        MINIMAP_MINIMIZED_HEIGHT
    } else {
        MINIMAP_HEIGHT
    };
    let bottom_gap = if state.show_stereo_out { 4.0 } else { 0.0 };
    let tracks_viewport_h =
        (total_h - RULER_HEIGHT - MARKER_LANE_HEIGHT - bottom_bar_h - bottom_gap).max(160.0);
    let resolved_heights = state.resolve_track_heights(&project.tracks, tracks_viewport_h);
    let content_tracks_h: f32 = resolved_heights.iter().sum();
    let max_vscroll = (content_tracks_h - tracks_viewport_h).max(0.0);
    state.vertical_scroll_y = state.vertical_scroll_y.clamp(0.0, max_vscroll);

    let origin = avail.min;
    let wave_left = origin.x + TRACK_HEADER_WIDTH;

    let ruler_rect = Rect::from_min_size(
        Pos2::new(wave_left, origin.y),
        Vec2::new(wave_w, RULER_HEIGHT),
    );
    let marker_rect = Rect::from_min_size(
        Pos2::new(wave_left, ruler_rect.bottom()),
        Vec2::new(wave_w, MARKER_LANE_HEIGHT),
    );
    let tracks_top = marker_rect.bottom();
    let all_tracks_full_rect = Rect::from_min_size(
        Pos2::new(origin.x, tracks_top),
        Vec2::new(total_w, tracks_viewport_h),
    );
    let all_tracks_wave_rect = Rect::from_min_size(
        Pos2::new(wave_left, tracks_top),
        Vec2::new(wave_w, tracks_viewport_h),
    );
    state.last_tracks_rect = all_tracks_wave_rect;

    let minimap_rect = Rect::from_min_size(
        Pos2::new(wave_left, all_tracks_wave_rect.bottom() + 4.0),
        Vec2::new(wave_w, bottom_bar_h),
    );

    // Precompute each track's (y_top, y_bottom) with vertical scroll applied
    let mut track_y_bounds: Vec<(f32, f32)> = Vec::with_capacity(num_tracks);
    {
        let mut cy = tracks_top - state.vertical_scroll_y;
        for &h in &resolved_heights {
            track_y_bounds.push((cy, cy + h));
            cy += h;
        }
    }

    let track_at_y = |y: f32| -> usize {
        for (idx, &(y0, y1)) in track_y_bounds.iter().enumerate() {
            if y >= y0 && y < y1 {
                return idx;
            }
        }
        if y < track_y_bounds.first().map(|b| b.0).unwrap_or(tracks_top) {
            0
        } else {
            num_tracks - 1
        }
    };

    // Allocate the entire timeline canvas region
    ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());

    // Handle mouse wheel:
    //   Cmd/Ctrl + Scroll (or pinch): horizontal time zoom
    //   Option/Alt + Scroll: vertical track height zoom!
    //   Plain vertical Scroll: scroll tracks vertically when taller than viewport
    //   Horizontal Scroll / Shift+Scroll: pan timeline horizontally (auto-pauses Follow Playhead!)
    let mut user_panned = false;
    if let Some(hover_pos) = ui.input(|i| i.pointer.hover_pos()) {
        if all_tracks_full_rect.contains(hover_pos) || ruler_rect.contains(hover_pos) {
            let (scroll_delta, zoom_delta, mods) = ui.input(|i| {
                (i.raw_scroll_delta, i.zoom_delta(), i.modifiers)
            });
            let ax = scroll_delta.x.abs();
            let ay = scroll_delta.y.abs();
            if (zoom_delta - 1.0).abs() > 0.001 {
                let anchor = state.x_to_sample(hover_pos.x, wave_left);
                state.zoom_around(anchor, 1.0 / zoom_delta as f64, wave_w);
            } else if ay > 0.1 && (mods.ctrl || mods.command) {
                let anchor = state.x_to_sample(hover_pos.x, wave_left);
                let factor = if scroll_delta.y > 0.0 { 0.82 } else { 1.22 };
                state.zoom_around(anchor, factor, wave_w);
            } else if ay > 0.1 && mods.alt {
                let factor = if scroll_delta.y > 0.0 { 1.12 } else { 0.89 };
                state.zoom_tracks_vertically(&project.tracks, tracks_viewport_h, factor);
            } else if ay > 0.1 && mods.shift {
                state.view_start_sample = (state.view_start_sample
                    - scroll_delta.y as f64 * state.samples_per_px * 1.5)
                    .max(0.0);
                user_panned = true;
                if is_playing_or_rec && state.follow_playhead {
                    state.follow_playhead = false;
                }
            } else if ay > 0.1 && ay >= ax {
                // Vertical-dominant scroll: ONLY scroll tracks up/down (never bleed into horizontal pan!)
                if max_vscroll > 0.0 {
                    state.vertical_scroll_y =
                        (state.vertical_scroll_y - scroll_delta.y * 1.2).clamp(0.0, max_vscroll);
                }
            } else if ax > 0.1 && ax > ay * 1.25 {
                // Clear horizontal-dominant gesture: ONLY pan timeline left/right
                state.view_start_sample = (state.view_start_sample
                    - scroll_delta.x as f64 * state.samples_per_px * 1.5)
                    .max(0.0);
                user_panned = true;
                if is_playing_or_rec && state.follow_playhead {
                    state.follow_playhead = false;
                }
            }
        }
    }

    // Smooth Logic-style Follow Playhead ("Catch / Scroll in Play") — never fights manual panning!
    if is_playing_or_rec
        && state.follow_playhead
        && !user_panned
        && state.drag_mode != DragMode::PanMinimap
    {
        state.follow_playhead_live(project.playhead, wave_w, is_recording);
    }

    // -------------------------------------------------------------------------
    // 1. Top-left corner header: Dynamic track counter + "+ Track" & "Fit" buttons
    // -------------------------------------------------------------------------
    {
        let corner_rect = Rect::from_min_size(
            origin,
            Vec2::new(TRACK_HEADER_WIDTH, RULER_HEIGHT + MARKER_LANE_HEIGHT),
        );
        let p = ui.painter();
        p.rect_filled(corner_rect, Rounding::ZERO, Color32::from_rgb(30, 36, 47));
        p.rect_stroke(
            corner_rect,
            Rounding::ZERO,
            Stroke::new(1.0_f32, Color32::from_rgb(60, 72, 92)),
        );
        let mut corner_ui = ui.new_child(egui::UiBuilder::new().max_rect(corner_rect.shrink(3.0)));
        corner_ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    RichText::new(format!("{}/{} TRK", num_tracks, MAX_TRACKS))
                        .font(FontId::monospace(10.0))
                        .color(Color32::from_rgb(170, 182, 198))
                        .strong(),
                );
                if ui
                    .add_enabled(
                        num_tracks < MAX_TRACKS,
                        egui::Button::new(
                            RichText::new("+ Trk")
                                .size(9.5)
                                .color(Color32::from_rgb(232, 245, 238))
                                .strong(),
                        )
                        .fill(Color32::from_rgb(32, 82, 54))
                        .small(),
                    )
                    .on_hover_text("Add Track (max 16)")
                    .clicked()
                {
                    actions.push(TimelineAction::AddTrack);
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Fit")
                                .size(9.5)
                                .color(Color32::from_rgb(232, 238, 248)),
                        )
                        .fill(Color32::from_rgb(41, 48, 61))
                        .small(),
                    )
                    .on_hover_text(format!(
                    "Reset track heights evenly (or double-click divider • {}Scroll zooms height)",
                    MOD_ALT
                ))
                    .clicked()
                {
                    state.reset_track_heights();
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label(
                    RichText::new("MARKERS (M / J / K)")
                        .font(FontId::monospace(9.0))
                        .color(Color32::from_rgb(215, 165, 70)),
                );
                if state.selected_clips.len() >= 2 {
                    let first_gid = project.clip_group_id(
                        state.selected_clips[0].0,
                        state.selected_clips[0].1,
                    );
                    let all_same_group = first_gid.is_some()
                        && state
                            .selected_clips
                            .iter()
                            .all(|&(ti, cid)| project.clip_group_id(ti, cid) == first_gid);
                    if !all_same_group {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(format!("Grp({})", state.selected_clips.len()))
                                        .font(FontId::monospace(8.5))
                                        .color(Color32::BLACK)
                                        .strong(),
                                )
                                .fill(Color32::from_rgb(72, 210, 175))
                                .small(),
                            )
                            .on_hover_text("Group selected clips into a synced Clip Group")
                            .clicked()
                        {
                            actions.push(TimelineAction::GroupSelectedClips(
                                state.selected_clips.clone(),
                            ));
                        }
                    }
                }
            });
        });
    }

    // -------------------------------------------------------------------------
    // 2. Time Ruler (HH:MM:SS + smaller .cc) & Start/End Cursor Handles
    // -------------------------------------------------------------------------
    draw_time_ruler(ui, project, state, ruler_rect, is_recording, &mut actions);

    // -------------------------------------------------------------------------
    // 3. Markers Lane
    // -------------------------------------------------------------------------
    draw_markers_lane(ui, project, state, marker_rect, is_recording, &mut actions);

    // -------------------------------------------------------------------------
    // 4. Dynamic 1..6 Tracks (Headers + Monochrome Waveform + Pro Tools Automation + Vertical Resize Dividers!)
    // -------------------------------------------------------------------------
    let tracks_clip_ui_rect = all_tracks_full_rect;
    for t_idx in 0..num_tracks {
        let (y0, y1) = track_y_bounds[t_idx];
        let th = y1 - y0;
        if y1 < tracks_clip_ui_rect.top() || y0 > tracks_clip_ui_rect.bottom() {
            continue;
        }
        let header_rect = Rect::from_min_size(
            Pos2::new(origin.x, y0),
            Vec2::new(TRACK_HEADER_WIDTH, th),
        );
        let wave_rect = Rect::from_min_size(
            Pos2::new(wave_left, y0),
            Vec2::new(wave_w, th),
        );
        let visible_header_rect = header_rect.intersect(tracks_clip_ui_rect);
        let visible_wave_rect = wave_rect.intersect(all_tracks_wave_rect);

        draw_track_header(
            ui,
            project,
            state,
            t_idx,
            header_rect,
            visible_header_rect,
            input_channel_count,
            input_channel_names,
            &mut actions,
        );
        let rec_for_track = live_recs.iter().find(|r| r.track_idx == t_idx).map(|r| {
            LiveRecPreview {
                track_idx: r.track_idx,
                start_sample: r.start_sample,
                input_sr: r.input_sr,
                samples: r.samples,
            }
        });
        draw_track_canvas(
            ui,
            project,
            state,
            t_idx,
            wave_rect,
            visible_wave_rect,
            &track_y_bounds,
            rec_for_track,
            is_recording,
            is_playing,
            &mut actions,
        );

        // Clear high-contrast 2px separator line between tracks + draggable resize divider!
        if y1 >= tracks_clip_ui_rect.top() && y1 <= tracks_clip_ui_rect.bottom() + 4.0 {
            let is_focus_edge =
                project.focused_track == t_idx || project.focused_track == t_idx + 1;
            ui.painter().line_segment(
                [
                    Pos2::new(origin.x, y1),
                    Pos2::new(all_tracks_wave_rect.right(), y1),
                ],
                Stroke::new(
                    2.0_f32,
                    if is_focus_edge {
                        Color32::from_rgb(82, 102, 134)
                    } else {
                        Color32::from_rgb(56, 68, 88)
                    },
                ),
            );

            let div_rect = Rect::from_min_max(
                Pos2::new(origin.x, y1 - 4.0),
                Pos2::new(all_tracks_wave_rect.right(), y1 + 4.0),
            )
            .intersect(tracks_clip_ui_rect);
            let div_resp = ui.interact(
                div_rect,
                ui.id().with(("track_vresize", t_idx)),
                Sense::click_and_drag(),
            );
            if div_resp.hovered() || div_resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                ui.painter().line_segment(
                    [
                        Pos2::new(origin.x, y1),
                        Pos2::new(all_tracks_wave_rect.right(), y1),
                    ],
                    Stroke::new(2.5_f32, Color32::from_rgb(100, 195, 255)),
                );
            }
            if div_resp.double_clicked() {
                state.reset_track_heights();
            }
            if div_resp.drag_started() {
                if let Some(pos) = div_resp.interact_pointer_pos() {
                    state.drag_mode = DragMode::ResizeTrackHeight {
                        track_idx: t_idx,
                        start_y: pos.y,
                        start_height: th,
                    };
                }
            }
            if div_resp.dragged() {
                if let DragMode::ResizeTrackHeight {
                    track_idx,
                    start_y,
                    start_height,
                } = state.drag_mode
                {
                    if track_idx == t_idx {
                        if let Some(pos) = div_resp.interact_pointer_pos() {
                            let new_h = (start_height + (pos.y - start_y))
                                .clamp(TRACK_MANUAL_MIN_HEIGHT, 560.0);
                            if state.track_heights.len() < num_tracks {
                                state.track_heights.resize(num_tracks, None);
                            }
                            state.track_heights[t_idx] = Some(new_h);
                        }
                    }
                }
            }
        }
    }

    // Subtle vertical scrollbar indicator when tracks exceed viewport height
    if max_vscroll > 0.0 {
        let sb_w = 7.0;
        let sb_track = Rect::from_min_max(
            Pos2::new(all_tracks_wave_rect.right() - sb_w, all_tracks_wave_rect.top()),
            Pos2::new(all_tracks_wave_rect.right(), all_tracks_wave_rect.bottom()),
        );
        let thumb_frac = (tracks_viewport_h / content_tracks_h).clamp(0.12, 1.0);
        let thumb_h = tracks_viewport_h * thumb_frac;
        let scroll_frac = (state.vertical_scroll_y / max_vscroll).clamp(0.0, 1.0);
        let thumb_y = sb_track.top() + scroll_frac * (tracks_viewport_h - thumb_h);
        let thumb_rect = Rect::from_min_size(Pos2::new(sb_track.left() + 1.0, thumb_y), Vec2::new(sb_w - 2.0, thumb_h));
        let p = ui.painter();
        p.rect_filled(sb_track, Rounding::ZERO, Color32::from_rgba_unmultiplied(12, 14, 18, 170));
        p.rect_filled(thumb_rect, Rounding::same(3.0), Color32::from_rgb(100, 115, 138));
    }

    // -------------------------------------------------------------------------
    // 5. Global Vertical Lines across all 4 tracks (Markers, Start, End, Playhead)
    // -------------------------------------------------------------------------
    {
        let p = ui.painter().with_clip_rect(all_tracks_wave_rect);

        // Marker guide lines
        for m in &project.markers {
            let x = state.sample_to_x(m.sample, wave_left);
            if x >= wave_left && x <= all_tracks_wave_rect.right() {
                draw_dashed_vline(
                    &p,
                    x,
                    all_tracks_wave_rect.top(),
                    all_tracks_wave_rect.bottom(),
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(235, 165, 50, 120)),
                );
            }
        }

        // Start Cursor (Yellow)
        let sx = state.sample_to_x(project.sel_start, wave_left);
        if sx >= wave_left && sx <= all_tracks_wave_rect.right() {
            p.line_segment(
                [
                    Pos2::new(sx, all_tracks_wave_rect.top()),
                    Pos2::new(sx, all_tracks_wave_rect.bottom()),
                ],
                Stroke::new(1.5_f32, Color32::from_rgb(245, 210, 65)),
            );
        }

        // End Cursor (Red)
        let ex = state.sample_to_x(project.sel_end, wave_left);
        if ex >= wave_left && ex <= all_tracks_wave_rect.right() {
            p.line_segment(
                [
                    Pos2::new(ex, all_tracks_wave_rect.top()),
                    Pos2::new(ex, all_tracks_wave_rect.bottom()),
                ],
                Stroke::new(1.5_f32, Color32::from_rgb(240, 80, 80)),
            );
        }

        // Playhead (Bright Crisp White/Cyan)
        let px = state.sample_to_x(project.playhead, wave_left);
        if px >= wave_left && px <= all_tracks_wave_rect.right() {
            p.line_segment(
                [
                    Pos2::new(px, all_tracks_wave_rect.top()),
                    Pos2::new(px, all_tracks_wave_rect.bottom()),
                ],
                Stroke::new(1.75_f32, Color32::from_rgb(255, 255, 255)),
            );
        }

        // Full-Length Transparent Ghost Clip Preview when dragging from Clip List onto timeline!
        if let Some(clip_list_id) = state.dragging_clip_list_id {
            if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                if all_tracks_wave_rect.contains(ptr) {
                    let t_idx = track_at_y(ptr.y);
                    let (ty0, ty1) = track_y_bounds[t_idx];
                    let drop_sample = snap_near_track_start(
                        state.x_to_sample(ptr.x, wave_left),
                        project.sample_rate,
                    );
                    let marker_x = state
                        .sample_to_x(drop_sample, wave_left)
                        .clamp(wave_left, all_tracks_wave_rect.right());
                    let lane_rect = Rect::from_min_max(
                        Pos2::new(wave_left, ty0),
                        Pos2::new(wave_left + wave_w, ty1),
                    )
                    .intersect(all_tracks_wave_rect);

                    // Subtle lane highlight
                    p.rect_filled(
                        lane_rect,
                        Rounding::ZERO,
                        Color32::from_rgba_unmultiplied(80, 175, 255, 20),
                    );

                    if let Some(item) = project.clip_list.iter().find(|c| c.id == clip_list_id) {
                        let clip_len = item.buffer.len() as u64;
                        let gx0 = state
                            .sample_to_x(drop_sample, wave_left)
                            .clamp(wave_left, all_tracks_wave_rect.right());
                        let gx1 = state
                            .sample_to_x(drop_sample.saturating_add(clip_len), wave_left)
                            .clamp(gx0 + 3.0, all_tracks_wave_rect.right());
                        let ghost_rect = Rect::from_min_max(
                            Pos2::new(gx0, lane_rect.top() + 1.0),
                            Pos2::new(gx1, lane_rect.bottom() - 1.0),
                        );
                        let ghost_hdr = Rect::from_min_max(
                            ghost_rect.min,
                            Pos2::new(ghost_rect.right(), (ghost_rect.top() + 16.0).min(ghost_rect.bottom())),
                        );
                        // Semi-transparent clip body & header showing exact duration footprint
                        p.rect_filled(
                            ghost_rect,
                            Rounding::same(2.0),
                            Color32::from_rgba_unmultiplied(62, 168, 255, 52),
                        );
                        p.rect_filled(
                            ghost_hdr,
                            Rounding::ZERO,
                            Color32::from_rgba_unmultiplied(54, 132, 218, 130),
                        );

                        // Transparent ghost waveform preview inside the drop footprint
                        let gw_top = ghost_hdr.bottom();
                        let gw_bot = ghost_rect.bottom();
                        if gw_bot > gw_top + 6.0 && clip_len > 0 {
                            let mid_y = 0.5 * (gw_top + gw_bot);
                            let half_h = (gw_bot - gw_top) * 0.44;
                            let w_stroke =
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(190, 232, 255, 130));
                            let px0 = gx0.floor() as i32;
                            let px1 = gx1.ceil() as i32;
                            for px_i in (px0..=px1).step_by(2) {
                                let px_f = px_i as f32;
                                let s0 = state
                                    .x_to_sample(px_f, wave_left)
                                    .saturating_sub(drop_sample)
                                    .min(clip_len) as usize;
                                let s1 = state
                                    .x_to_sample(px_f + 2.0, wave_left)
                                    .saturating_sub(drop_sample)
                                    .min(clip_len) as usize;
                                if s1 <= s0 || s0 >= item.buffer.left.len() {
                                    continue;
                                }
                                let pk = item.buffer.peaks.query_range(
                                    &item.buffer.left,
                                    item.buffer.right.as_deref(),
                                    s0,
                                    s1,
                                );
                                let env = pk.max.abs().max(pk.min.abs());
                                let amp = (env * state.vertical_zoom).clamp(0.0, 1.0);
                                let yt = mid_y - amp * half_h;
                                let yb = (mid_y + amp * half_h).max(yt + 1.0);
                                p.line_segment(
                                    [Pos2::new(px_f + 0.5, yt), Pos2::new(px_f + 0.5, yb)],
                                    w_stroke,
                                );
                            }
                        }

                        p.rect_stroke(
                            ghost_rect,
                            Rounding::same(2.0),
                            Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(125, 220, 255, 220)),
                        );

                        if ghost_rect.width() > 36.0 {
                            let dur_s = clip_len as f64 / project.sample_rate.max(1) as f64;
                            let lbl = format!("{} ({:.2}s)", item.name, dur_s);
                            p.text(
                                Pos2::new(ghost_hdr.left() + 5.0, ghost_hdr.center().y),
                                egui::Align2::LEFT_CENTER,
                                lbl,
                                FontId::monospace(9.5),
                                Color32::from_rgba_unmultiplied(245, 252, 255, 235),
                            );
                        }
                    }

                    // Crisp start insertion line at snapped drop position
                    p.line_segment(
                        [
                            Pos2::new(marker_x, lane_rect.top()),
                            Pos2::new(marker_x, lane_rect.bottom()),
                        ],
                        Stroke::new(2.0_f32, Color32::from_rgb(120, 220, 255)),
                    );

                    if ui.input(|i| i.pointer.any_released()) {
                        actions.push(TimelineAction::DropClipListItem {
                            clip_list_id,
                            track_idx: t_idx,
                            sample: drop_sample,
                        });
                        state.dragging_clip_list_id = None;
                    }
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // 6. Fixed STEREO OUT Master Bus Strip (left of bottom preview) + Project Minimap
    //    (Toggleable exclusively via View -> Show STEREO OUT Strip)
    // -------------------------------------------------------------------------
    let stereo_out_full_rect = Rect::from_min_size(
        Pos2::new(origin.x, minimap_rect.top()),
        Vec2::new(total_w, minimap_rect.height()),
    );
    if state.show_stereo_out {
        let stereo_out_rect = Rect::from_min_size(
            Pos2::new(origin.x, minimap_rect.top()),
            Vec2::new(TRACK_HEADER_WIDTH, minimap_rect.height()),
        );
        draw_stereo_out_strip(ui, project, state, stereo_out_rect, &mut actions);
        draw_project_minimap(
            ui,
            project,
            state,
            minimap_rect,
            wave_w,
            is_playing_or_rec,
            live_recs,
        );
    }

    // Clip List drag-and-drop overlay onto STEREO OUT (painted AFTER STEREO OUT & Minimap so it is never covered!)
    if let Some(clip_list_id) = state.dragging_clip_list_id {
        if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
            if !all_tracks_wave_rect.contains(ptr) {
                let bottom_strip_rect = Rect::from_min_size(
                    Pos2::new(origin.x, minimap_rect.top()),
                    Vec2::new(total_w, minimap_rect.height().max(24.0)),
                );
                if state.show_stereo_out && bottom_strip_rect.contains(ptr) {
                    let drop_sample = if ptr.x >= wave_left {
                        snap_near_track_start(
                            state.x_to_sample(ptr.x, wave_left),
                            project.sample_rate,
                        )
                    } else {
                        0
                    };
                    let marker_x = state
                        .sample_to_x(drop_sample, wave_left)
                        .clamp(wave_left, wave_left + wave_w);
                    let bp = ui.painter();
                    bp.rect_filled(
                        bottom_strip_rect,
                        Rounding::same(2.0),
                        Color32::from_rgba_unmultiplied(52, 211, 153, 68),
                    );
                    if let Some(item) = project.clip_list.iter().find(|c| c.id == clip_list_id) {
                        let clip_len = item.buffer.len();
                        if clip_len > 0 {
                            let end_x = state
                                .sample_to_x(drop_sample + clip_len, wave_left)
                                .clamp(marker_x + 4.0, wave_left + wave_w);
                            let ghost_r = Rect::from_min_max(
                                Pos2::new(marker_x, bottom_strip_rect.top() + 2.0),
                                Pos2::new(end_x, bottom_strip_rect.bottom() - 2.0),
                            );
                            bp.rect_filled(
                                ghost_r,
                                Rounding::same(2.0),
                                Color32::from_rgba_unmultiplied(80, 240, 175, 48),
                            );
                            bp.rect_stroke(
                                ghost_r,
                                Rounding::same(2.0),
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(150, 255, 210, 180),
                                ),
                            );
                        }
                    }
                    bp.rect_stroke(
                        bottom_strip_rect,
                        Rounding::same(2.0),
                        Stroke::new(1.8_f32, Color32::from_rgb(80, 240, 175)),
                    );
                    // Crisp vertical insertion marker matching OS Finder/Explorer drop onto STEREO OUT!
                    bp.line_segment(
                        [
                            Pos2::new(marker_x, bottom_strip_rect.top()),
                            Pos2::new(marker_x, bottom_strip_rect.bottom()),
                        ],
                        Stroke::new(2.4_f32, Color32::from_rgb(165, 255, 215)),
                    );
                    bp.text(
                        bottom_strip_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!(
                            "+ Drop on STEREO OUT → Create New Track at {}",
                            crate::model::format_timecode_full(drop_sample, project.sample_rate)
                        ),
                        FontId::monospace(11.0),
                        Color32::WHITE,
                    );
                    if ui.input(|i| i.pointer.any_released()) {
                        actions.push(TimelineAction::DropClipListItemNewTrack {
                            clip_list_id,
                            sample: drop_sample,
                        });
                        state.dragging_clip_list_id = None;
                    }
                } else if ui.input(|i| i.pointer.any_released()) {
                    state.dragging_clip_list_id = None;
                }
            }
        }
    }

    // Live visual drop target when hovering OS audio files over tracks OR over STEREO OUT (= New Track!)
    // Uses real-time OS cursor coordinates because winit does NOT emit CursorMoved during Finder/Explorer drags!
    let hovering_os_files = ui.input(|i| !i.raw.hovered_files.is_empty());
    let dropped_files: Vec<std::path::PathBuf> = ui.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .filter_map(|f| f.path.clone())
            .collect()
    });
    let os_drag_ptr = if hovering_os_files || !dropped_files.is_empty() {
        live_os_drag_pointer_pos(ui.ctx())
            .or_else(|| ui.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos())))
    } else {
        None
    };

    if hovering_os_files {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
        if let Some(ptr) = os_drag_ptr {
            let p_top = ui.painter();
            if all_tracks_full_rect.contains(ptr) {
                let t_idx = track_at_y(ptr.y);
                let (ty0, ty1) = track_y_bounds[t_idx];
                let lane_rect = Rect::from_min_max(
                    Pos2::new(wave_left, ty0),
                    Pos2::new(wave_left + wave_w, ty1),
                )
                .intersect(all_tracks_wave_rect);
                let sample = if ptr.x >= wave_left {
                    snap_near_track_start(
                        state.x_to_sample(ptr.x, wave_left),
                        project.sample_rate,
                    )
                } else {
                    0
                };
                let marker_x = state
                    .sample_to_x(sample, wave_left)
                    .clamp(lane_rect.left(), lane_rect.right());
                p_top.rect_filled(
                    lane_rect,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(64, 175, 255, 42),
                );
                p_top.rect_stroke(
                    lane_rect,
                    Rounding::ZERO,
                    Stroke::new(1.5_f32, Color32::from_rgb(95, 200, 255)),
                );
                p_top.line_segment(
                    [
                        Pos2::new(marker_x, lane_rect.top()),
                        Pos2::new(marker_x, lane_rect.bottom()),
                    ],
                    Stroke::new(2.2_f32, Color32::from_rgb(120, 225, 255)),
                );
                p_top.text(
                    Pos2::new(
                        (marker_x + 8.0).min(lane_rect.right() - 200.0).max(lane_rect.left() + 6.0),
                        lane_rect.top() + 14.0,
                    ),
                    egui::Align2::LEFT_CENTER,
                    format!(
                        "Drop on Track {} at {}",
                        t_idx + 1,
                        crate::model::format_timecode_full(sample, project.sample_rate)
                    ),
                    FontId::monospace(10.5),
                    Color32::from_rgb(235, 248, 255),
                );
            } else if state.show_stereo_out && stereo_out_full_rect.contains(ptr) {
                let sample = if ptr.x >= wave_left {
                    snap_near_track_start(
                        state.x_to_sample(ptr.x, wave_left),
                        project.sample_rate,
                    )
                } else {
                    0
                };
                let marker_x = state
                    .sample_to_x(sample, wave_left)
                    .clamp(wave_left, wave_left + wave_w);
                p_top.rect_filled(
                    stereo_out_full_rect,
                    Rounding::same(2.0),
                    Color32::from_rgba_unmultiplied(52, 211, 153, 68),
                );
                p_top.rect_stroke(
                    stereo_out_full_rect,
                    Rounding::same(2.0),
                    Stroke::new(1.8_f32, Color32::from_rgb(80, 240, 175)),
                );
                p_top.line_segment(
                    [
                        Pos2::new(marker_x, stereo_out_full_rect.top()),
                        Pos2::new(marker_x, stereo_out_full_rect.bottom()),
                    ],
                    Stroke::new(2.2_f32, Color32::from_rgb(160, 255, 210)),
                );
                p_top.text(
                    stereo_out_full_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!(
                        "+ Drop on STEREO OUT → Create New Track at {}",
                        crate::model::format_timecode_full(sample, project.sample_rate)
                    ),
                    FontId::monospace(11.0),
                    Color32::WHITE,
                );
            }
        }
    }

    // Handle dropped OS files onto specific tracks OR onto STEREO OUT (creates a new track!)
    if !dropped_files.is_empty() {
        if let Some(ptr) = os_drag_ptr {
            if all_tracks_full_rect.contains(ptr) {
                let t_idx = track_at_y(ptr.y);
                let sample = if ptr.x >= wave_left {
                    snap_near_track_start(
                        state.x_to_sample(ptr.x, wave_left),
                        project.sample_rate,
                    )
                } else {
                    0
                };
                actions.push(TimelineAction::DropExternalFiles {
                    paths: dropped_files,
                    track_idx: t_idx,
                    sample,
                });
            } else if state.show_stereo_out && stereo_out_full_rect.contains(ptr) {
                let sample = if ptr.x >= wave_left {
                    snap_near_track_start(
                        state.x_to_sample(ptr.x, wave_left),
                        project.sample_rate,
                    )
                } else {
                    0
                };
                actions.push(TimelineAction::DropExternalFilesNewTrack {
                    paths: dropped_files,
                    sample,
                });
            }
        }
    }

    // Release active drag on mouse up
    if ui.input(|i| i.pointer.any_released() || !i.pointer.any_down()) {
        if ui.input(|i| i.pointer.any_released()) {
            if let DragMode::MoveAutoPointsGroup { track, .. } = state.drag_mode {
                if track < project.tracks.len() {
                    project.tracks[track].automation.sort_dedup();
                }
            }
            state.drag_mode = DragMode::None;
            state.undo_pushed_for_drag = false;
            state.auto_group_drag_orig.clear();
            state.clip_drag_items.clear();
        }
        if !ui.input(|i| i.pointer.any_down()) {
            state.auto_mod_click_consumed = false;
            state.suppress_context_menu = false;
        }
    }

    actions
}

fn draw_time_ruler(
    ui: &mut Ui,
    project: &mut Project,
    state: &mut TimelineState,
    rect: Rect,
    is_recording: bool,
    actions: &mut Vec<TimelineAction>,
) {
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(28, 34, 44));
    p.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.5_f32, Color32::from_rgb(66, 78, 98)),
    );

    let sr = project.sample_rate as f64;
    let secs_per_px = state.samples_per_px / sr;
    let min_label_px = 95.0;
    let min_step_secs = secs_per_px * min_label_px;

    let candidates = [
        0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0,
        600.0,
    ];
    let step_secs = candidates
        .iter()
        .copied()
        .find(|&c| c >= min_step_secs)
        .unwrap_or(600.0);

    let view_start_secs = state.view_start_sample / sr;
    let view_end_secs = (state.view_start_sample + rect.width() as f64 * state.samples_per_px) / sr;
    let first_tick = (view_start_secs / step_secs).floor() as i64;
    let last_tick = (view_end_secs / step_secs).ceil() as i64;

    for k in first_tick..=last_tick {
        if k < 0 {
            continue;
        }
        let t_secs = k as f64 * step_secs;
        let sample = (t_secs * sr).round() as u64;
        let x = state.sample_to_x(sample, rect.left());
        if x < rect.left() - 40.0 || x > rect.right() + 40.0 {
            continue;
        }

        // Major tick
        p.line_segment(
            [Pos2::new(x, rect.bottom() - 8.0), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0_f32, Color32::from_rgb(100, 110, 125)),
        );

        let (hms, cs) = format_timecode_parts(sample, project.sample_rate);
        let cs_nodot = cs.trim_start_matches('.');
        let hms_galley = p.layout_no_wrap(
            hms,
            FontId::monospace(10.5),
            Color32::from_rgb(225, 232, 244),
        );
        let hms_w = hms_galley.size().x;
        p.galley(Pos2::new(x + 3.0, rect.top() + 3.0), hms_galley, Color32::WHITE);
        p.text(
            Pos2::new(x + 3.0 + hms_w + 1.5, rect.top() + 2.5),
            egui::Align2::LEFT_TOP,
            cs_nodot,
            FontId::monospace(8.0),
            Color32::from_rgb(175, 190, 212),
        );

        // Minor subdivisions
        let sub = 5;
        for s in 1..sub {
            let sub_secs = t_secs + (s as f64 / sub as f64) * step_secs;
            let sx = state.sample_to_x((sub_secs * sr).round() as u64, rect.left());
            if sx >= rect.left() && sx <= rect.right() {
                p.line_segment(
                    [Pos2::new(sx, rect.bottom() - 4.0), Pos2::new(sx, rect.bottom())],
                    Stroke::new(1.0_f32, Color32::from_rgb(55, 62, 74)),
                );
            }
        }
    }

    // Draw Start (Yellow S), End (Red E), and Playhead (White ▼) handles on ruler
    let sx = state.sample_to_x(project.sel_start, rect.left());
    let ex = state.sample_to_x(project.sel_end, rect.left());
    let px = state.sample_to_x(project.playhead, rect.left());

    if sx >= rect.left() - 10.0 && sx <= rect.right() + 10.0 {
        let r = Rect::from_min_size(Pos2::new(sx - 6.0, rect.bottom() - 13.0), Vec2::new(12.0, 13.0));
        p.rect_filled(r, Rounding::same(2.0), Color32::from_rgb(245, 210, 65));
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            "S",
            FontId::monospace(9.5),
            Color32::BLACK,
        );
    }

    if ex >= rect.left() - 10.0 && ex <= rect.right() + 10.0 {
        let r = Rect::from_min_size(Pos2::new(ex - 6.0, rect.bottom() - 13.0), Vec2::new(12.0, 13.0));
        p.rect_filled(r, Rounding::same(2.0), Color32::from_rgb(235, 75, 75));
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            "E",
            FontId::monospace(9.5),
            Color32::WHITE,
        );
    }

    if px >= rect.left() - 10.0 && px <= rect.right() + 10.0 {
        p.add(Shape::convex_polygon(
            vec![
                Pos2::new(px - 5.0, rect.top() + 1.0),
                Pos2::new(px + 5.0, rect.top() + 1.0),
                Pos2::new(px, rect.top() + 9.0),
            ],
            Color32::WHITE,
            Stroke::NONE,
        ));
    }

    // Ruler interaction: Start (S) & End (E) markers ALWAYS take strict priority over Playhead!
    let resp = ui.interact(rect, ui.id().with("qep_ruler"), Sense::click_and_drag());
    let hit_radius = 13.0_f32;
    let pick_se_handle = |pos: Pos2| -> Option<DragMode> {
        let ds = (pos.x - sx).abs();
        let de = (pos.x - ex).abs();
        let hit_s = ds <= hit_radius;
        let hit_e = de <= hit_radius;
        match (hit_s, hit_e) {
            (true, true) => {
                if (sx - ex).abs() < 1.0 {
                    // When S and E coincide, clicking slightly right grabs E, left grabs S
                    if pos.x >= sx {
                        Some(DragMode::MoveEndCursor)
                    } else {
                        Some(DragMode::MoveStartCursor)
                    }
                } else if ds <= de {
                    Some(DragMode::MoveStartCursor)
                } else {
                    Some(DragMode::MoveEndCursor)
                }
            }
            (true, false) => Some(DragMode::MoveStartCursor),
            (false, true) => Some(DragMode::MoveEndCursor),
            (false, false) => None,
        }
    };

    // Visual cursor lock feedback when hovering near Start (S) or End (E) handle
    if let Some(hp) = ui.input(|i| i.pointer.hover_pos()) {
        if rect.contains(hp) && pick_se_handle(hp).is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }

    let press_origin = ui.input(|i| i.pointer.press_origin());
    if resp.drag_started() {
        if let Some(pos) = press_origin.or_else(|| resp.interact_pointer_pos()) {
            if let Some(se_mode) = pick_se_handle(pos) {
                state.drag_mode = se_mode;
            } else if !is_recording {
                state.drag_mode = DragMode::ScrubPlayhead;
                let s = state.x_to_sample(pos.x, rect.left());
                project.playhead = s;
                actions.push(TimelineAction::Seek(s));
            }
        }
    } else if resp.clicked() {
        if let Some(pos) = press_origin.or_else(|| resp.interact_pointer_pos()) {
            // Clicking directly on S or E handle never accidentally jumps Playhead!
            if !is_recording && pick_se_handle(pos).is_none() {
                let s = state.x_to_sample(pos.x, rect.left());
                project.playhead = s;
                actions.push(TimelineAction::Seek(s));
            }
        }
    }
    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let s = state.x_to_sample(pos.x, rect.left());
            match state.drag_mode {
                DragMode::MoveStartCursor => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    project.sel_start = s.min(project.sel_end);
                }
                DragMode::MoveEndCursor => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    project.sel_end = s.max(project.sel_start);
                }
                DragMode::ScrubPlayhead if !is_recording => {
                    project.playhead = s;
                    actions.push(TimelineAction::Seek(s));
                }
                _ => {}
            }
        }
    }
}

fn draw_markers_lane(
    ui: &mut Ui,
    project: &mut Project,
    state: &mut TimelineState,
    rect: Rect,
    is_recording: bool,
    actions: &mut Vec<TimelineAction>,
) {
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(20, 24, 32));
    p.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.5_f32, Color32::from_rgb(62, 74, 94)),
    );

    // IMPORTANT: Register background lane interaction BEFORE marker tags so marker tags sit ON TOP
    // in egui's z-order and receive double-clicks to delete reliably!
    let lane_resp = ui.interact(rect, ui.id().with("marker_lane_bg"), Sense::click());

    let markers_copy = project.markers.clone();
    let mut clicked_marker: Option<(u64, u64)> = None;
    let mut remove_marker: Option<u64> = None;
    let mut marker_hit_rects: Vec<Rect> = Vec::with_capacity(markers_copy.len());

    for m in &markers_copy {
        let x = state.sample_to_x(m.sample, rect.left());
        if x < rect.left() - 40.0 || x > rect.right() + 40.0 {
            continue;
        }
        let tag_rect = Rect::from_min_size(
            Pos2::new(x, rect.top() + 2.0),
            Vec2::new((m.label.len() as f32 * 6.5 + 10.0).max(24.0), rect.height() - 4.0),
        );
        let hit_rect = tag_rect.expand2(Vec2::new(3.0, 2.0));
        marker_hit_rects.push(hit_rect);

        p.rect_filled(tag_rect, Rounding::same(2.0), Color32::from_rgb(225, 145, 35));
        p.text(
            Pos2::new(tag_rect.left() + 4.0, tag_rect.center().y),
            egui::Align2::LEFT_CENTER,
            &m.label,
            FontId::monospace(9.5),
            Color32::from_rgb(15, 15, 15),
        );

        let m_resp = ui.interact(
            hit_rect,
            ui.id().with(("marker_tag", m.id)),
            Sense::click_and_drag(),
        );
        if m_resp.double_clicked() {
            remove_marker = Some(m.id);
        } else if m_resp.clicked() {
            clicked_marker = Some((m.id, m.sample));
        }
        if m_resp.drag_started() {
            state.drag_mode = DragMode::MoveMarker { marker_id: m.id };
            state.undo_pushed_for_drag = false;
        }
        if m_resp.dragged() {
            if let DragMode::MoveMarker { marker_id } = state.drag_mode {
                if marker_id == m.id {
                    if let Some(pos) = m_resp.interact_pointer_pos() {
                        if !state.undo_pushed_for_drag {
                            project.push_undo();
                            state.undo_pushed_for_drag = true;
                        }
                        let new_s = state.x_to_sample(pos.x, rect.left());
                        if let Some(mm) = project.markers.iter_mut().find(|x| x.id == m.id) {
                            mm.sample = new_s;
                        }
                        project.markers.sort_by_key(|x| x.sample);
                    }
                }
            }
        }
        m_resp.context_menu(|ui| {
            if ui.button("Jump Playhead to Marker").clicked() {
                project.playhead = m.sample;
                actions.push(TimelineAction::Seek(m.sample));
                ui.close_menu();
            }
            if ui.button("Delete Marker (Double-Click)").clicked() {
                remove_marker = Some(m.id);
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(format!("Delete All Markers ({})", project.markers.len()))
                .clicked()
            {
                actions.push(TimelineAction::DeleteAllMarkers);
                ui.close_menu();
            }
        });
    }

    if lane_resp.secondary_clicked() {
        state.context_menu_marker_sample = lane_resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.hover_pos()))
            .map(|pos| state.x_to_sample(pos.x, rect.left()));
    }

    lane_resp.context_menu(|ui| {
        if let Some(s) = state.context_menu_marker_sample {
            if ui.button("Add Marker Here").clicked() {
                actions.push(TimelineAction::AddMarkerAt(s));
                ui.close_menu();
            }
        }
        if !project.markers.is_empty() {
            ui.separator();
            if ui
                .button(format!("Delete All Markers ({})", project.markers.len()))
                .clicked()
            {
                actions.push(TimelineAction::DeleteAllMarkers);
                ui.close_menu();
            }
        }
    });

    if let Some(id) = remove_marker {
        project.remove_marker_by_id(id);
    } else if let Some((_, sample)) = clicked_marker {
        if is_recording {
            // While recording, inspect marker by scrolling view without seeking the live recording playhead!
            state.follow_playhead = false;
            state.ensure_visible(sample, rect.width());
        } else {
            project.playhead = sample;
            actions.push(TimelineAction::Seek(sample));
        }
    }

    // Double-click empty marker lane (away from existing markers) to add a marker
    if remove_marker.is_none() && lane_resp.double_clicked() {
        if let Some(pos) = lane_resp.interact_pointer_pos() {
            if !marker_hit_rects.iter().any(|r| r.contains(pos)) {
                let s = state.x_to_sample(pos.x, rect.left());
                actions.push(TimelineAction::AddMarkerAt(s));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_track_header(
    ui: &mut Ui,
    project: &mut Project,
    state: &mut TimelineState,
    t_idx: usize,
    rect: Rect,
    clip_rect: Rect,
    input_channel_count: usize,
    input_channel_names: &[String],
    actions: &mut Vec<TimelineAction>,
) {
    let is_focused = project.focused_track == t_idx;
    let is_selected = project.is_track_selected(t_idx);
    let bg = if is_focused {
        Color32::from_rgb(38, 46, 60)
    } else if is_selected {
        Color32::from_rgb(34, 43, 57)
    } else {
        Color32::from_rgb(29, 35, 45)
    };

    let p = ui.painter().with_clip_rect(clip_rect);
    p.rect_filled(rect, Rounding::ZERO, bg);
    p.rect_stroke(
        rect,
        Rounding::ZERO,
        Stroke::new(
            1.0_f32,
            if is_focused {
                Color32::from_rgb(80, 98, 128)
            } else if is_selected {
                Color32::from_rgb(66, 118, 148)
            } else {
                Color32::from_rgb(54, 65, 84)
            },
        ),
    );

    // Bright focus/selection bar on the left edge
    if is_selected {
        let accent = Rect::from_min_size(rect.min, Vec2::new(4.5, rect.height()));
        let accent_col = if is_focused {
            Color32::from_rgb(52, 211, 153)
        } else {
            Color32::from_rgb(56, 189, 248)
        };
        p.rect_filled(accent, Rounding::ZERO, accent_col);
    }

    let hdr_mods = ui.input(|i| i.modifiers);

    // Track Header background click / double-click / right-click context menu
    let hdr_bg_resp = ui.interact(
        clip_rect,
        ui.id().with(("track_header_bg", t_idx)),
        Sense::click(),
    );
    if hdr_bg_resp.double_clicked() {
        project.select_only_track(t_idx);
        project.select_all_on_track();
    } else if hdr_bg_resp.clicked() {
        if hdr_mods.command {
            project.toggle_track_selected(t_idx);
        } else if hdr_mods.shift {
            project.select_track_range(project.focused_track, t_idx);
        } else {
            project.select_only_track(t_idx);
            if project.selection_range().is_none() && project.tracks[t_idx].end_sample() > 0 {
                project.select_all_on_track();
            }
        }
    }
    hdr_bg_resp.context_menu(|ui| {
        if !project.is_track_selected(t_idx) {
            project.select_only_track(t_idx);
        }
        let sel_count = project.active_selected_tracks().len();
        let has_sel = project.selection_range().is_some();
        ui.label(
            RichText::new(if sel_count > 1 {
                format!("Track {} (Selected: {})", t_idx + 1, project.selected_tracks_label())
            } else {
                format!("Track {} Actions", t_idx + 1)
            })
            .size(11.0)
            .color(Color32::from_rgb(165, 175, 190))
            .strong(),
        );
        ui.separator();
        if ui.button("Rename Track...").clicked() {
            state.renaming_track = Some(t_idx);
            state.rename_track_buf = project.tracks[t_idx].name.clone();
            state.rename_track_just_opened = true;
            ui.close_menu();
        }
        let sel_targets = project.active_selected_tracks();
        let mut is_min = sel_targets.iter().all(|&i| project.tracks[i].minimal_view);
        let min_lbl = if sel_targets.len() > 1 {
            format!("Minimal View ({} Selected: R/M/S, In, Vol)", sel_targets.len())
        } else {
            "Minimal View (R/M/S, Input, Vol)".to_string()
        };
        if ui.checkbox(&mut is_min, min_lbl).clicked() {
            if state.track_heights.len() < project.tracks.len() {
                state.track_heights.resize(project.tracks.len(), None);
            }
            for ti in sel_targets {
                project.tracks[ti].minimal_view = is_min;
                state.track_heights[ti] = if is_min {
                    Some(TRACK_MINIMAL_HEIGHT)
                } else {
                    None
                };
            }
            ui.close_menu();
        }
        if project.tracks.len() > 1 {
            let all_min = project.tracks.iter().all(|t| t.minimal_view);
            if ui
                .button(if all_min {
                    "All Tracks: Full View"
                } else {
                    "All Tracks: Minimal View"
                })
                .clicked()
            {
                let target = !all_min;
                state.track_heights.resize(project.tracks.len(), None);
                for (i, tr) in project.tracks.iter_mut().enumerate() {
                    tr.minimal_view = target;
                    state.track_heights[i] = if target {
                        Some(TRACK_MINIMAL_HEIGHT)
                    } else {
                        None
                    };
                }
                ui.close_menu();
            }
        }
        if ui.button("Select All Tracks").clicked() {
            project.select_all_tracks();
            ui.close_menu();
        }
        let sum_lbl = if sel_count > 1 {
            format!(
                "Sum Selection ({}) → Clip List (F9)",
                project.selected_tracks_label()
            )
        } else {
            "Copy Selection → Clip List (F9)".to_string()
        };
        if ui.add_enabled(has_sel, egui::Button::new(sum_lbl)).clicked() {
            actions.push(TimelineAction::CopySelectionToClipList);
            ui.close_menu();
        }
        ui.separator();
        if ui.button(format!("Select All on Track ({}A)", MOD_PRIMARY)).clicked() {
            project.select_all_on_track();
            ui.close_menu();
        }
        if ui.button(format!("Copy Track Audio ({}C)", MOD_PRIMARY)).clicked() {
            project.select_all_on_track();
            actions.push(TimelineAction::Copy);
            ui.close_menu();
        }
        if ui.button(format!("Cut Track Audio ({}X)", MOD_PRIMARY)).clicked() {
            project.select_all_on_track();
            actions.push(TimelineAction::Cut);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                project.clipboard.is_some(),
                egui::Button::new(format!("Paste at Playhead ({}V)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::Paste);
            ui.close_menu();
        }
        ui.separator();
        if ui.button("Align Track Start to Playhead").clicked() {
            if let Some(first) = project.tracks[t_idx]
                .clips
                .iter()
                .map(|c| c.timeline_start)
                .min()
            {
                let delta = project.playhead as i64 - first as i64;
                if delta != 0 {
                    project.push_undo();
                    project.shift_whole_track_no_undo(t_idx, delta);
                    actions.push(TimelineAction::GraphChanged);
                }
            }
            ui.close_menu();
        }
        if ui.button("Clear / Delete Track Audio").clicked() {
            actions.push(TimelineAction::ClearTrack(t_idx));
            ui.close_menu();
        }
        ui.separator();
        ui.menu_button("Make Track Mono From", |ui| {
            for src in [MonoSource::Left, MonoSource::Right, MonoSource::Both] {
                if ui.button(src.label()).clicked() {
                    actions.push(TimelineAction::MakeTrackMono {
                        track_idx: t_idx,
                        source: src,
                    });
                    ui.close_menu();
                }
            }
        });
        if ui.button("4-Band EQ...").clicked() {
            actions.push(TimelineAction::OpenEq(t_idx));
            ui.close_menu();
        }
        if ui.button("One-Knob Comp (1:2.4)...").clicked() {
            actions.push(TimelineAction::OpenComp(t_idx));
            ui.close_menu();
        }
        if ui.button("Soft Limiter / Field Rescue (SLM)...").clicked() {
            actions.push(TimelineAction::OpenSlm(t_idx));
            ui.close_menu();
        }
        if ui.button("Brickwall Limiter (LIM)...").clicked() {
            actions.push(TimelineAction::OpenLim(t_idx));
            ui.close_menu();
        }
        ui.separator();
        if ui
            .add_enabled(
                project.tracks.len() < MAX_TRACKS,
                egui::Button::new("Add Track (max 16)"),
            )
            .clicked()
        {
            actions.push(TimelineAction::AddTrack);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                project.tracks.len() > 1,
                egui::Button::new(if sel_count > 1 {
                    format!("Remove {} Selected Tracks", sel_count)
                } else {
                    format!("Remove Track {}", t_idx + 1)
                }),
            )
            .clicked()
        {
            if sel_count > 1 {
                actions.push(TimelineAction::RemoveSelectedTracks);
            } else {
                actions.push(TimelineAction::RemoveTrack(t_idx));
            }
            ui.close_menu();
        }
    });

    let inner = rect.shrink2(Vec2::new(8.0, 5.0));
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child_ui.set_clip_rect(clip_rect);

    child_ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            // Compact one-click multi-track selection toggle box (crisp vector checkmark — zero missing glyphs!)
            let sel_box = egui::Button::new("")
                .fill(if is_focused {
                    Color32::from_rgb(52, 211, 153)
                } else if is_selected {
                    Color32::from_rgb(56, 189, 248)
                } else {
                    Color32::from_rgb(34, 38, 46)
                })
                .min_size(Vec2::new(16.0, 16.0));
            let sel_resp = ui
                .add(sel_box)
                .on_hover_text("Toggle track in multi-track selection (sum to Clip List with F9)");
            if is_selected {
                let r = sel_resp.rect;
                let p1 = Pos2::new(r.left() + r.width() * 0.22, r.top() + r.height() * 0.54);
                let p2 = Pos2::new(r.left() + r.width() * 0.44, r.top() + r.height() * 0.76);
                let p3 = Pos2::new(r.left() + r.width() * 0.80, r.top() + r.height() * 0.26);
                ui.painter().line_segment([p1, p2], Stroke::new(1.8_f32, Color32::BLACK));
                ui.painter().line_segment([p2, p3], Stroke::new(1.8_f32, Color32::BLACK));
            }
            if sel_resp.clicked() {
                project.toggle_track_selected(t_idx);
            }

            let lbl_col = if is_selected {
                Color32::from_rgb(245, 250, 255)
            } else {
                Color32::from_rgb(170, 180, 195)
            };

            if state.renaming_track == Some(t_idx) {
                let ed = ui.add(
                    egui::TextEdit::singleline(&mut state.rename_track_buf)
                        .desired_width(92.0)
                        .font(FontId::monospace(10.5)),
                );
                if state.rename_track_just_opened {
                    ed.request_focus();
                    state.rename_track_just_opened = false;
                }
                let pressed_enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                let pressed_esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                if pressed_esc {
                    state.renaming_track = None;
                } else if pressed_enter || ed.lost_focus() {
                    let trimmed = state.rename_track_buf.trim();
                    if !trimmed.is_empty() && trimmed != project.tracks[t_idx].name {
                        project.push_undo();
                        project.tracks[t_idx].name = trimmed.to_string();
                    }
                    state.renaming_track = None;
                }
            } else {
                let title_resp = ui
                    .selectable_label(
                        is_selected,
                        RichText::new(format!("T{} {}", t_idx + 1, project.tracks[t_idx].name))
                            .font(FontId::monospace(11.0))
                            .color(lbl_col)
                            .strong(),
                    )
                    .on_hover_text(format!(
                    "Click to focus • Double-click to rename track • {}Click multi-select • Shift+Click range",
                    MOD_PRIMARY
                ));
                if title_resp.double_clicked() {
                    state.renaming_track = Some(t_idx);
                    state.rename_track_buf = project.tracks[t_idx].name.clone();
                    state.rename_track_just_opened = true;
                } else if title_resp.clicked() {
                    if hdr_mods.command {
                        project.toggle_track_selected(t_idx);
                    } else if hdr_mods.shift {
                        project.select_track_range(project.focused_track, t_idx);
                    } else {
                        project.select_only_track(t_idx);
                        if project.selection_range().is_none()
                            && project.tracks[t_idx].end_sample() > 0
                        {
                            project.select_all_on_track();
                        }
                    }
                }
                title_resp.context_menu(|ui| {
                    if !project.is_track_selected(t_idx) {
                        project.select_only_track(t_idx);
                    }
                    let sel_count = project.active_selected_tracks().len();
                    let has_sel = project.selection_range().is_some();
                    if ui.button("Rename Track...").clicked() {
                        state.renaming_track = Some(t_idx);
                        state.rename_track_buf = project.tracks[t_idx].name.clone();
                        state.rename_track_just_opened = true;
                        ui.close_menu();
                    }
                    let sel_targets = project.active_selected_tracks();
                    let mut is_min = sel_targets.iter().all(|&i| project.tracks[i].minimal_view);
                    let min_lbl = if sel_targets.len() > 1 {
                        format!("Minimal View ({} Selected: R/M/S, In, Vol)", sel_targets.len())
                    } else {
                        "Minimal View (R/M/S, Input, Vol)".to_string()
                    };
                    if ui.checkbox(&mut is_min, min_lbl).clicked() {
                        if state.track_heights.len() < project.tracks.len() {
                            state.track_heights.resize(project.tracks.len(), None);
                        }
                        for ti in sel_targets {
                            project.tracks[ti].minimal_view = is_min;
                            state.track_heights[ti] = if is_min {
                                Some(TRACK_MINIMAL_HEIGHT)
                            } else {
                                None
                            };
                        }
                        ui.close_menu();
                    }
                    if project.tracks.len() > 1 {
                        let all_min = project.tracks.iter().all(|t| t.minimal_view);
                        if ui
                            .button(if all_min {
                                "All Tracks: Full View"
                            } else {
                                "All Tracks: Minimal View"
                            })
                            .clicked()
                        {
                            let target = !all_min;
                            state.track_heights.resize(project.tracks.len(), None);
                            for (i, tr) in project.tracks.iter_mut().enumerate() {
                                tr.minimal_view = target;
                                state.track_heights[i] = if target {
                                    Some(TRACK_MINIMAL_HEIGHT)
                                } else {
                                    None
                                };
                            }
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button("Select All Tracks").clicked() {
                        project.select_all_tracks();
                        ui.close_menu();
                    }
                    let sum_lbl = if sel_count > 1 {
                        format!(
                            "Sum Selection ({}) → Clip List (F9)",
                            project.selected_tracks_label()
                        )
                    } else {
                        "Copy Selection → Clip List (F9)".to_string()
                    };
                    if ui.add_enabled(has_sel, egui::Button::new(sum_lbl)).clicked() {
                        actions.push(TimelineAction::CopySelectionToClipList);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button(format!("Select All on Track ({}A)", MOD_PRIMARY)).clicked() {
                        project.select_all_on_track();
                        ui.close_menu();
                    }
                    if ui.button(format!("Copy Track Audio ({}C)", MOD_PRIMARY)).clicked() {
                        project.select_all_on_track();
                        actions.push(TimelineAction::Copy);
                        ui.close_menu();
                    }
                    if ui.button(format!("Cut Track Audio ({}X)", MOD_PRIMARY)).clicked() {
                        project.select_all_on_track();
                        actions.push(TimelineAction::Cut);
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(
                            project.clipboard.is_some(),
                            egui::Button::new(format!("Paste at Playhead ({}V)", MOD_PRIMARY)),
                        )
                        .clicked()
                    {
                        actions.push(TimelineAction::Paste);
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Make Track Mono From", |ui| {
                        for src in [MonoSource::Left, MonoSource::Right, MonoSource::Both] {
                            if ui.button(src.label()).clicked() {
                                actions.push(TimelineAction::MakeTrackMono {
                                    track_idx: t_idx,
                                    source: src,
                                });
                                ui.close_menu();
                            }
                        }
                    });
                    if ui.button("4-Band EQ...").clicked() {
                        actions.push(TimelineAction::OpenEq(t_idx));
                        ui.close_menu();
                    }
                    if ui.button("One-Knob Comp (1:2.4)...").clicked() {
                        actions.push(TimelineAction::OpenComp(t_idx));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Clear / Delete Track Audio").clicked() {
                        actions.push(TimelineAction::ClearTrack(t_idx));
                        ui.close_menu();
                    }
                });
            }
        });

        let minimal = project.tracks[t_idx].minimal_view;

        // Row 2: Track DSP strip — EQ, CMP, SLM, LIM (hidden in Minimal View)
        if !minimal {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;

            let eq_on = project.tracks[t_idx].eq.enabled;
            let eq_btn = egui::Button::new(
                RichText::new("EQ")
                    .font(FontId::monospace(9.0))
                    .color(if eq_on {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(185, 195, 210)
                    })
                    .strong(),
            )
            .fill(if eq_on {
                Color32::from_rgb(65, 195, 245)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(32.0, 18.0));
            let eq_resp = ui
                .add(eq_btn)
                .on_hover_text("4-Band Broadcast EQ (100Hz / 600Hz / 3.5kHz / 15kHz) • Right-click to toggle bypass");
            if eq_resp.clicked() {
                actions.push(TimelineAction::OpenEq(t_idx));
            } else if eq_resp.secondary_clicked() {
                actions.push(TimelineAction::ToggleEq(t_idx));
            }

            let comp_on = project.tracks[t_idx].comp.is_active();
            let cmp_btn = egui::Button::new(
                RichText::new("CMP")
                    .font(FontId::monospace(9.0))
                    .color(if comp_on {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(185, 195, 210)
                    })
                    .strong(),
            )
            .fill(if comp_on {
                Color32::from_rgb(240, 165, 42)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(34.0, 18.0));
            let cmp_resp = ui
                .add(cmp_btn)
                .on_hover_text("One-Knob Compressor (1:2.4 / 10ms Att / 200ms Rel) • Right-click to toggle bypass");
            if cmp_resp.clicked() {
                actions.push(TimelineAction::OpenComp(t_idx));
            } else if cmp_resp.secondary_clicked() {
                actions.push(TimelineAction::ToggleComp(t_idx));
            }

            let slm_on = project.tracks[t_idx].slm.is_active();
            let slm_btn = egui::Button::new(
                RichText::new("SLM")
                    .font(FontId::monospace(9.0))
                    .color(if slm_on {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(185, 195, 210)
                    })
                    .strong(),
            )
            .fill(if slm_on {
                Color32::from_rgb(238, 92, 128)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(34.0, 18.0));
            let slm_resp = ui
                .add(slm_btn)
                .on_hover_text(
                    "Soft Limiter / Field Recording Tamer (SLM) • Click to engage & tune • Right-click to toggle bypass",
                );
            if slm_resp.clicked() {
                actions.push(TimelineAction::OpenSlm(t_idx));
            } else if slm_resp.secondary_clicked() {
                actions.push(TimelineAction::ToggleSlm(t_idx));
            }

            let lim_on = project.tracks[t_idx].limiter.is_active();
            let lim_btn = egui::Button::new(
                RichText::new("LIM")
                    .font(FontId::monospace(9.0))
                    .color(if lim_on {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(185, 195, 210)
                    })
                    .strong(),
            )
            .fill(if lim_on {
                Color32::from_rgb(215, 48, 48)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(34.0, 18.0));
            let lim_resp = ui
                .add(lim_btn)
                .on_hover_text(
                    "Track Brickwall Peak Limiter (LIM) • Click to open • Right-click to toggle on/off",
                );
            if lim_resp.clicked() {
                actions.push(TimelineAction::OpenLim(t_idx));
            } else if lim_resp.secondary_clicked() {
                actions.push(TimelineAction::ToggleLim(t_idx));
            }
        });
        }

        // Row 3: R (Multi-track Arm), M (Mute), S (Solo), and SYNC (hidden in Minimal View)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let tr = &mut project.tracks[t_idx];

            let arm_btn = egui::Button::new(
                RichText::new("R")
                    .font(FontId::monospace(10.5))
                    .color(if tr.arm {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(170, 175, 185)
                    })
                    .strong(),
            )
            .fill(if tr.arm {
                Color32::from_rgb(195, 35, 35)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(24.0, 20.0));
            if ui
                .add(arm_btn)
                .on_hover_text(format!(
                    "Arm track for Recording ({}R on focused track • multiple tracks can be armed)",
                    MOD_ALT
                ))
                .clicked()
            {
                // Independent multi-track arm toggle!
                tr.arm = !tr.arm;
                actions.push(TimelineAction::RoutingChanged);
            }

            let mute_btn = egui::Button::new(
                RichText::new("M")
                    .font(FontId::monospace(10.5))
                    .color(if tr.mute {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(170, 175, 185)
                    })
                    .strong(),
            )
            .fill(if tr.mute {
                Color32::from_rgb(235, 180, 45)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(24.0, 20.0));
            if ui
                .add(mute_btn)
                .on_hover_text(format!("Mute Track ({}M)", MOD_ALT))
                .clicked()
            {
                tr.mute = !tr.mute;
                actions.push(TimelineAction::GraphChanged);
            }

            let solo_btn = egui::Button::new(
                RichText::new("S")
                    .font(FontId::monospace(10.5))
                    .color(if tr.solo {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(170, 175, 185)
                    })
                    .strong(),
            )
            .fill(if tr.solo {
                Color32::from_rgb(75, 205, 115)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(24.0, 20.0));
            if ui
                .add(solo_btn)
                .on_hover_text(format!("Solo Track ({}S)", MOD_ALT))
                .clicked()
            {
                tr.solo = !tr.solo;
                actions.push(TimelineAction::GraphChanged);
            }

            if !minimal {
            let sync_btn = egui::Button::new(
                RichText::new("SYNC")
                    .font(FontId::monospace(9.5))
                    .color(if tr.sync {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(155, 165, 180)
                    })
                    .strong(),
            )
            .fill(if tr.sync {
                Color32::from_rgb(70, 175, 240)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(40.0, 20.0));
            if ui
                .add(sync_btn)
                .on_hover_text(format!("QEP Sync Track {} (Shift+{})", t_idx + 1, t_idx + 1))
                .clicked()
            {
                tr.sync = !tr.sync;
            }
            }
        });

        // Per-Track Audio Interface Input Selector + PC Loopback + Mono/Stereo toggle!
        {
            let hw_ch = input_channel_count.max(1);
            let tr = &mut project.tracks[t_idx];
            if tr.input_loopback {
                tr.input_stereo = true;
            }
            // Clamp channel safely to current hardware interface
            if tr.input_stereo && hw_ch >= 2 {
                tr.input_channel = tr.input_channel.min(hw_ch - 2);
            } else {
                tr.input_channel = tr.input_channel.min(hw_ch - 1);
            }

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;

                // MO / ST toggle pill (locked to ST while PC Loopback is active)
                let ms_lbl = if tr.input_stereo { "ST" } else { "MO" };
                let ms_btn = egui::Button::new(
                    RichText::new(ms_lbl)
                        .font(FontId::monospace(9.5))
                        .color(if tr.input_loopback {
                            Color32::from_rgb(105, 240, 210)
                        } else if tr.input_stereo {
                            Color32::from_rgb(150, 225, 255)
                        } else {
                            Color32::from_rgb(235, 210, 130)
                        })
                        .strong(),
                )
                .fill(if tr.input_loopback {
                    Color32::from_rgb(24, 52, 58)
                } else {
                    Color32::from_rgb(28, 34, 44)
                })
                .min_size(Vec2::new(26.0, 18.0));

                let ms_tip = if tr.input_loopback {
                    "Loopback record (stereo) — captures all system output excluding TinyDAW"
                } else {
                    "Toggle Recording Input: Mono (MO) / Stereo (ST)"
                };
                if ui.add(ms_btn).on_hover_text(ms_tip).clicked() && !tr.input_loopback {
                    tr.input_stereo = !tr.input_stereo;
                    if tr.input_stereo && hw_ch >= 2 {
                        tr.input_channel = tr.input_channel.min(hw_ch - 2);
                    }
                    actions.push(TimelineAction::RoutingChanged);
                }

                // Hardware Input Channel & Loopback record (stereo) ComboBox
                let cur_label = if tr.input_loopback {
                    "Loopback record".to_string()
                } else if tr.input_stereo {
                    if hw_ch >= 2 {
                        format_input_stereo_label(input_channel_names, tr.input_channel, false)
                    } else {
                        format!(
                            "{} (1ch)",
                            format_input_mono_label(input_channel_names, 0, false)
                        )
                    }
                } else {
                    format_input_mono_label(input_channel_names, tr.input_channel, false)
                };

                egui::ComboBox::from_id_salt(("track_in_sel", t_idx))
                    .width(104.0)
                    .selected_text(
                        RichText::new(&cur_label)
                            .font(FontId::monospace(9.5))
                            .color(if tr.arm {
                                Color32::from_rgb(255, 212, 192)
                            } else if tr.input_loopback {
                                Color32::from_rgb(115, 232, 255)
                            } else {
                                Color32::from_rgb(230, 238, 248)
                            }),
                    )
                    .show_ui(ui, |ui| {
                        // Built-in System Loopback (excludes TinyDAW's own playback, auto-switches track to Stereo!)
                        if ui
                            .selectable_label(
                                tr.input_loopback,
                                RichText::new("Loopback record (stereo)")
                                    .color(Color32::from_rgb(125, 235, 255))
                                    .strong(),
                            )
                            .on_hover_text(
                                "Loopback record (stereo): record all system output audio WITHOUT TinyDAW's own playback",
                            )
                            .clicked()
                        {
                            tr.input_loopback = true;
                            tr.input_stereo = true;
                            actions.push(TimelineAction::RoutingChanged);
                        }
                        ui.separator();

                        if tr.input_stereo {
                            if hw_ch < 2 {
                                let lbl = format!(
                                    "{} (Device 1ch)",
                                    format_input_mono_label(input_channel_names, 0, false)
                                );
                                if ui
                                    .selectable_label(!tr.input_loopback && tr.input_channel == 0, lbl)
                                    .clicked()
                                {
                                    tr.input_loopback = false;
                                    tr.input_channel = 0;
                                    actions.push(TimelineAction::RoutingChanged);
                                }
                            } else {
                                for c in 0..(hw_ch - 1) {
                                    let lbl = format_input_stereo_label(
                                        input_channel_names,
                                        c,
                                        true,
                                    );
                                    if ui
                                        .selectable_label(!tr.input_loopback && tr.input_channel == c, lbl)
                                        .clicked()
                                    {
                                        tr.input_loopback = false;
                                        tr.input_channel = c;
                                        actions.push(TimelineAction::RoutingChanged);
                                    }
                                }
                            }
                        } else {
                            for c in 0..hw_ch {
                                let lbl = format_input_mono_label(input_channel_names, c, true);
                                if ui
                                    .selectable_label(!tr.input_loopback && tr.input_channel == c, lbl)
                                    .clicked()
                                {
                                    tr.input_loopback = false;
                                    tr.input_channel = c;
                                    actions.push(TimelineAction::RoutingChanged);
                                }
                            }
                        }
                    });
            });
        }

        // Volume slider (-60 to +12 dB) — high-contrast studio rail & handle; double-click resets to 0.0 dB!
        let tr = &mut project.tracks[t_idx];
        ui.horizontal(|ui| {
            let ptr_dbl = ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
            let ptr_pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));

            let lbl_col = if is_focused {
                Color32::from_rgb(205, 222, 242)
            } else {
                Color32::from_rgb(155, 168, 188)
            };
            let lbl_resp = ui
                .add(
                    egui::Label::new(
                        RichText::new("VOL")
                            .font(FontId::monospace(9.0))
                            .color(lbl_col)
                            .strong(),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("Double-click to reset volume to 0.0 dB");

            let sl = ui
                .scope(|ui| {
                    let vis = ui.visuals_mut();
                    vis.widgets.inactive.bg_fill = Color32::from_rgb(9, 13, 19);
                    vis.widgets.inactive.weak_bg_fill = Color32::from_rgb(9, 13, 19);
                    vis.widgets.inactive.bg_stroke = Stroke::new(
                        1.1_f32,
                        if is_focused {
                            Color32::from_rgb(112, 160, 212)
                        } else {
                            Color32::from_rgb(76, 94, 120)
                        },
                    );
                    vis.widgets.inactive.fg_stroke = Stroke::new(
                        1.6_f32,
                        if is_focused {
                            Color32::from_rgb(235, 246, 255)
                        } else {
                            Color32::from_rgb(198, 214, 232)
                        },
                    );
                    vis.widgets.hovered.bg_fill = Color32::from_rgb(14, 20, 28);
                    vis.widgets.hovered.bg_stroke =
                        Stroke::new(1.3_f32, Color32::from_rgb(130, 210, 255));
                    vis.widgets.hovered.fg_stroke = Stroke::new(1.8_f32, Color32::WHITE);
                    vis.widgets.active.bg_fill = Color32::from_rgb(16, 24, 34);
                    vis.widgets.active.bg_stroke =
                        Stroke::new(1.4_f32, Color32::from_rgb(250, 215, 95));
                    vis.widgets.active.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
                    vis.selection.bg_fill = if is_focused {
                        Color32::from_rgb(46, 152, 232)
                    } else {
                        Color32::from_rgb(38, 114, 174)
                    };
                    ui.add(
                        egui::Slider::new(&mut tr.volume_db, MIN_DB..=MAX_DB)
                            .show_value(false)
                            .trailing_fill(true)
                            .step_by(0.5),
                    )
                    .on_hover_text("Track Volume (double-click to reset to 0.0 dB)")
                })
                .inner;
            let vol_txt = if tr.volume_db <= MIN_DB + 0.5 {
                "-∞".to_string()
            } else {
                format!("{:+.1}", tr.volume_db)
            };
            let val_resp = ui
                .add(
                    egui::Label::new(
                        RichText::new(vol_txt)
                            .font(FontId::monospace(9.5))
                            .color(if is_focused {
                                Color32::from_rgb(228, 238, 250)
                            } else {
                                Color32::from_rgb(182, 196, 212)
                            }),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("Double-click to reset volume to 0.0 dB");

            let sl_rect_dbl = ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
            if sl.double_clicked()
                || sl_rect_dbl
                || lbl_resp.double_clicked()
                || val_resp.double_clicked()
            {
                tr.volume_db = 0.0;
                actions.push(TimelineAction::GraphChanged);
            } else if sl.changed() {
                actions.push(TimelineAction::GraphChanged);
            }
        });

        // Row 6 & 7: Per-Track Panning L/R and Reverb/Delay buttons (hidden in Minimal View)
        if !minimal {
        let tr = &mut project.tracks[t_idx];
        ui.horizontal(|ui| {
            let ptr_dbl = ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
            let ptr_pos = ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));

            let pan_lbl_col = if is_focused {
                Color32::from_rgb(205, 222, 242)
            } else {
                Color32::from_rgb(155, 168, 188)
            };
            let pan_lbl = ui
                .add(
                    egui::Label::new(
                        RichText::new("PAN")
                            .font(FontId::monospace(9.0))
                            .color(pan_lbl_col)
                            .strong(),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("Double-click to reset Pan to Center (0)");
            let sl = ui
                .scope(|ui| {
                    let vis = ui.visuals_mut();
                    vis.widgets.inactive.bg_fill = Color32::from_rgb(9, 13, 19);
                    vis.widgets.inactive.weak_bg_fill = Color32::from_rgb(9, 13, 19);
                    vis.widgets.inactive.bg_stroke = Stroke::new(
                        1.1_f32,
                        if is_focused {
                            Color32::from_rgb(112, 160, 212)
                        } else {
                            Color32::from_rgb(76, 94, 120)
                        },
                    );
                    vis.widgets.inactive.fg_stroke = Stroke::new(
                        1.6_f32,
                        if is_focused {
                            Color32::from_rgb(235, 246, 255)
                        } else {
                            Color32::from_rgb(198, 214, 232)
                        },
                    );
                    vis.widgets.hovered.bg_fill = Color32::from_rgb(14, 20, 28);
                    vis.widgets.hovered.bg_stroke =
                        Stroke::new(1.3_f32, Color32::from_rgb(130, 210, 255));
                    vis.widgets.hovered.fg_stroke = Stroke::new(1.8_f32, Color32::WHITE);
                    vis.widgets.active.bg_fill = Color32::from_rgb(16, 24, 34);
                    vis.widgets.active.bg_stroke =
                        Stroke::new(1.4_f32, Color32::from_rgb(250, 215, 95));
                    vis.widgets.active.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
                    let r = ui
                        .add(
                            egui::Slider::new(&mut tr.pan, -1.0..=1.0)
                                .show_value(false)
                                .step_by(0.05),
                        )
                        .on_hover_text("Track Pan L / R (double-click to reset to Center)");
                    // Crisp Center (0) detent tick right on the Pan rail
                    let cx = r.rect.center().x;
                    ui.painter().line_segment(
                        [
                            Pos2::new(cx, r.rect.top() + 2.0),
                            Pos2::new(cx, r.rect.bottom() - 2.0),
                        ],
                        Stroke::new(
                            1.0_f32,
                            if is_focused {
                                Color32::from_rgba_unmultiplied(150, 195, 240, 175)
                            } else {
                                Color32::from_rgba_unmultiplied(120, 145, 175, 130)
                            },
                        ),
                    );
                    r
                })
                .inner;
            let pan_pct = (tr.pan * 100.0).round() as i32;
            let pan_txt = if pan_pct.abs() < 2 {
                "  C ".to_string()
            } else if pan_pct < 0 {
                format!("L{:>3}", -pan_pct)
            } else {
                format!("R{:>3}", pan_pct)
            };
            let pan_val = ui
                .add(
                    egui::Label::new(
                        RichText::new(pan_txt)
                            .font(FontId::monospace(9.5))
                            .color(if pan_pct.abs() < 2 {
                                if is_focused {
                                    Color32::from_rgb(210, 224, 240)
                                } else {
                                    Color32::from_rgb(168, 182, 200)
                                }
                            } else {
                                Color32::from_rgb(130, 220, 255)
                            }),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("Double-click to reset Pan to Center (0)");

            let sl_rect_dbl = ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
            if sl.double_clicked()
                || sl_rect_dbl
                || pan_lbl.double_clicked()
                || pan_val.double_clicked()
            {
                tr.pan = 0.0;
                actions.push(TimelineAction::GraphChanged);
            } else if sl.changed() {
                if tr.pan.abs() < 0.03 {
                    tr.pan = 0.0;
                }
                actions.push(TimelineAction::GraphChanged);
            }
        });

        // Row 6: Per-Track Reverb (RVB) & Delay (DLY) buttons right below Volume bar!
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;

            let rvb_on = project.tracks[t_idx].reverb.is_active();
            let rvb_btn = egui::Button::new(
                RichText::new("RVB")
                    .font(FontId::monospace(9.0))
                    .color(if rvb_on {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(185, 195, 210)
                    })
                    .strong(),
            )
            .fill(if rvb_on {
                Color32::from_rgb(172, 128, 255)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(44.0, 18.0));
            let rvb_resp = ui
                .add(rvb_btn)
                .on_hover_text("Stereo Reverb (Short / Long, Wet/Dry, Reverb Time) • Right-click to toggle bypass");
            if rvb_resp.clicked() {
                actions.push(TimelineAction::OpenReverb(t_idx));
            } else if rvb_resp.secondary_clicked() {
                actions.push(TimelineAction::ToggleReverb(t_idx));
            }

            let dly_on = project.tracks[t_idx].delay.is_active();
            let dly_btn = egui::Button::new(
                RichText::new("DLY")
                    .font(FontId::monospace(9.0))
                    .color(if dly_on {
                        Color32::BLACK
                    } else {
                        Color32::from_rgb(185, 195, 210)
                    })
                    .strong(),
            )
            .fill(if dly_on {
                Color32::from_rgb(56, 214, 196)
            } else {
                Color32::from_rgb(34, 38, 46)
            })
            .min_size(Vec2::new(44.0, 18.0));
            let dly_resp = ui
                .add(dly_btn)
                .on_hover_text("Stereo Delay (Wet/Dry, Delay Time) • Right-click to toggle bypass");
            if dly_resp.clicked() {
                actions.push(TimelineAction::OpenDelay(t_idx));
            } else if dly_resp.secondary_clicked() {
                actions.push(TimelineAction::ToggleDelay(t_idx));
            }
        });
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_track_canvas(
    ui: &mut Ui,
    project: &mut Project,
    state: &mut TimelineState,
    t_idx: usize,
    rect: Rect,
    clip_rect: Rect,
    track_y_bounds: &[(f32, f32)],
    live_rec: Option<LiveRecPreview<'_>>,
    is_recording: bool,
    is_playing: bool,
    actions: &mut Vec<TimelineAction>,
) {
    let is_focused = project.focused_track == t_idx;
    let is_selected = project.is_track_selected(t_idx);
    // Deep pitch-dark obsidian waveform well for MAXIMUM contrast against elevated slate UI chrome!
    let bg = if is_focused {
        Color32::from_rgb(13, 16, 22)
    } else if is_selected {
        Color32::from_rgb(11, 15, 21)
    } else {
        Color32::from_rgb(8, 10, 14)
    };

    let p = ui.painter().with_clip_rect(clip_rect);
    p.rect_filled(rect, Rounding::ZERO, bg);
    p.rect_stroke(
        rect,
        Rounding::ZERO,
        Stroke::new(
            1.0_f32,
            if is_focused {
                Color32::from_rgb(76, 94, 122)
            } else if is_selected {
                Color32::from_rgb(62, 108, 138)
            } else {
                Color32::from_rgb(48, 58, 76)
            },
        ),
    );

    // Waveform drawing area (below 16px clip header strip)
    let wave_area = Rect::from_min_max(
        Pos2::new(rect.left(), rect.top() + 16.0),
        Pos2::new(rect.right(), rect.bottom() - 2.0),
    );
    let mid_y = wave_area.center().y;
    let half_h = (wave_area.height() * 0.48).max(4.0);

    // Selection highlight on ALL selected tracks (supports single-track & multi-track selection!)
    if is_selected {
        if let Some((s, e)) = project.selection_range() {
            let x0 = state.sample_to_x(s, rect.left()).clamp(rect.left(), rect.right());
            let x1 = state.sample_to_x(e, rect.left()).clamp(rect.left(), rect.right());
            if x1 > x0 {
                let sel_fill = if is_focused {
                    Color32::from_rgba_unmultiplied(64, 215, 130, 44)
                } else {
                    Color32::from_rgba_unmultiplied(56, 189, 248, 40)
                };
                p.rect_filled(
                    Rect::from_min_max(Pos2::new(x0, rect.top()), Pos2::new(x1, rect.bottom())),
                    Rounding::ZERO,
                    sel_fill,
                );
            }
        }
    }

    // -------------------------------------------------------------------------
    // Monochrome Crisp Waveform Renderer (ZERO SMOOTHING!)
    // -------------------------------------------------------------------------
    let track = &project.tracks[t_idx];
    let track_vol = db_to_linear(track.volume_db);
    let wave_color = if track.mute {
        Color32::from_rgb(95, 104, 118)
    } else if is_selected {
        Color32::from_rgb(248, 251, 255) // Razor-sharp pure bright white against obsidian well
    } else {
        Color32::from_rgb(206, 214, 226)
    };

    let mut clip_fx_rects: Vec<(u64, Rect)> = Vec::new();
    let clip_header_rects: Vec<(u64, Rect, Rect, u64, u64)> = track
        .clips
        .iter()
        .filter_map(|clip| {
            let x0 = state.sample_to_x(clip.timeline_start, rect.left());
            let x1 = state.sample_to_x(clip.timeline_end(), rect.left());
            if x1 < rect.left() || x0 > rect.right() {
                return None;
            }
            let cx0 = x0.max(rect.left());
            let cx1 = x1.min(rect.right());
            let clip_full_rect = Rect::from_min_max(
                Pos2::new(cx0, rect.top() + 1.0),
                Pos2::new(cx1, rect.bottom() - 1.0),
            );

            // Subtle clip block background (dimmed overlay when clip is muted!)
            p.rect_filled(
                clip_full_rect,
                Rounding::ZERO,
                if clip.muted {
                    Color32::from_rgba_unmultiplied(12, 14, 18, 120)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 7)
                },
            );

            // Clip header bar (15px) for clip name, selection & dragging
            let hdr_rect = Rect::from_min_max(
                Pos2::new(cx0, rect.top() + 1.0),
                Pos2::new(cx1, rect.top() + 16.0),
            );
            let is_multi_sel = state.selected_clips.contains(&(t_idx, clip.id));
            let is_clip_sel = state.selected_clip == Some((t_idx, clip.id)) || is_multi_sel;
            let hdr_fill = if clip.muted {
                if is_clip_sel {
                    Color32::from_rgb(72, 56, 58)
                } else {
                    Color32::from_rgb(38, 34, 38)
                }
            } else if is_clip_sel {
                Color32::from_rgb(48, 104, 182)
            } else {
                Color32::from_rgb(38, 46, 60)
            };
            p.rect_filled(hdr_rect, Rounding::ZERO, hdr_fill);

            // Colored top stripe for grouped clips
            if let Some(gid) = clip.group_id {
                let gcol = clip_group_color(gid);
                p.rect_filled(
                    Rect::from_min_size(hdr_rect.min, Vec2::new(hdr_rect.width(), 2.5)),
                    Rounding::ZERO,
                    gcol,
                );
            }

            // Visual grab-bar cue when an active sub-selection cuts inside this clip:
            // clicking or dragging this highlighted header segment immediately slices Left | Mid | Right!
            if is_selected {
                if let Some((sel_s, sel_e)) = project.selection_range() {
                    let overlaps_sub = sel_s < clip.timeline_end()
                        && sel_e > clip.timeline_start
                        && (sel_s > clip.timeline_start || sel_e < clip.timeline_end());
                    if overlaps_sub {
                        let hs0 = state
                            .sample_to_x(sel_s.max(clip.timeline_start), rect.left())
                            .clamp(cx0, cx1);
                        let hs1 = state
                            .sample_to_x(sel_e.min(clip.timeline_end()), rect.left())
                            .clamp(cx0, cx1);
                        if hs1 > hs0 + 1.0 {
                            let seg_rect = Rect::from_min_max(
                                Pos2::new(hs0, hdr_rect.top()),
                                Pos2::new(hs1, hdr_rect.bottom()),
                            );
                            p.rect_filled(
                                seg_rect,
                                Rounding::ZERO,
                                Color32::from_rgba_unmultiplied(52, 211, 153, 145),
                            );
                            p.rect_stroke(
                                seg_rect,
                                Rounding::ZERO,
                                Stroke::new(1.0_f32, Color32::from_rgb(125, 245, 198)),
                            );
                        }
                    }
                }
            }

            let mut text_x = cx0 + 5.0;
            if let Some(gid) = clip.group_id {
                if cx1 - cx0 > 26.0 {
                    let gnum = clip_group_display_number(project, gid);
                    let badge_txt = format!("G{}", gnum);
                    let badge_w = (badge_txt.len() as f32 * 5.8 + 8.0).max(20.0);
                    let badge_rect = Rect::from_min_size(
                        Pos2::new(cx0 + 3.0, hdr_rect.top() + 3.0),
                        Vec2::new(badge_w, hdr_rect.height() - 5.0),
                    );
                    p.rect_filled(badge_rect, Rounding::same(2.0), clip_group_color(gid));
                    p.text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        badge_txt,
                        FontId::monospace(8.5),
                        Color32::from_rgb(14, 18, 24),
                    );
                    text_x = badge_rect.right() + 4.0;
                }
            }

            if clip.muted && cx1 - text_x > 36.0 {
                let m_rect = Rect::from_min_size(
                    Pos2::new(text_x, hdr_rect.top() + 3.0),
                    Vec2::new(34.0, hdr_rect.height() - 5.0),
                );
                p.rect_filled(m_rect, Rounding::same(2.0), Color32::from_rgb(190, 72, 58));
                p.text(
                    m_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "MUTE",
                    FontId::monospace(8.0),
                    Color32::WHITE,
                );
                text_x = m_rect.right() + 4.0;
            }

            // Clip-Based Processing (`FX`) button right inside the clip header bar!
            // Bright amber-gold when active; dimmed warm-amber when configured but bypassed; right-click toggles ON/OFF.
            let mut name_right_limit = cx1 - 3.0;
            if cx1 - cx0 >= 30.0 {
                let fx_w = 22.0_f32;
                let fx_rect = Rect::from_min_size(
                    Pos2::new(cx1 - fx_w - 2.0, hdr_rect.top() + 2.0),
                    Vec2::new(fx_w, (hdr_rect.height() - 4.0).max(9.0)),
                );
                let fx_active = clip.fx.is_active();
                let fx_bypassed_cfg = !clip.fx.enabled && clip.fx.has_any_configured();
                let fx_fill = if fx_active {
                    Color32::from_rgb(245, 168, 42)
                } else if fx_bypassed_cfg {
                    Color32::from_rgb(72, 58, 36)
                } else {
                    Color32::from_rgb(52, 62, 78)
                };
                p.rect_filled(fx_rect, Rounding::same(2.0), fx_fill);
                p.rect_stroke(
                    fx_rect,
                    Rounding::same(2.0),
                    Stroke::new(
                        0.9_f32,
                        if fx_active {
                            Color32::from_rgb(255, 226, 130)
                        } else if fx_bypassed_cfg {
                            Color32::from_rgb(195, 140, 48)
                        } else {
                            Color32::from_rgb(92, 108, 132)
                        },
                    ),
                );
                p.text(
                    fx_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "FX",
                    FontId::monospace(8.0),
                    if fx_active {
                        Color32::from_rgb(16, 18, 22)
                    } else if fx_bypassed_cfg {
                        Color32::from_rgb(235, 188, 95)
                    } else {
                        Color32::from_rgb(205, 215, 230)
                    },
                );
                clip_fx_rects.push((clip.id, fx_rect));
                name_right_limit = fx_rect.left() - 3.0;
            }

            if name_right_limit - text_x > 16.0 {
                let clip_name_p = p.with_clip_rect(Rect::from_min_max(
                    Pos2::new(text_x, hdr_rect.top()),
                    Pos2::new(name_right_limit, hdr_rect.bottom()),
                ));
                clip_name_p.text(
                    Pos2::new(text_x, hdr_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &clip.name,
                    FontId::monospace(9.5),
                    if clip.muted {
                        Color32::from_rgb(140, 146, 158)
                    } else if is_clip_sel {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(225, 232, 244)
                    },
                );
            }

            // Crisp clip boundary vertical ticks & multi-select highlight frame
            if is_multi_sel {
                let border_col = clip
                    .group_id
                    .map(clip_group_color)
                    .unwrap_or_else(|| Color32::from_rgb(90, 210, 255));
                p.rect_stroke(
                    clip_full_rect.shrink(0.5),
                    Rounding::ZERO,
                    Stroke::new(1.5_f32, border_col),
                );
            } else {
                p.line_segment(
                    [Pos2::new(cx0, rect.top()), Pos2::new(cx0, rect.bottom())],
                    Stroke::new(1.0_f32, Color32::from_rgb(88, 102, 125)),
                );
                p.line_segment(
                    [Pos2::new(cx1, rect.top()), Pos2::new(cx1, rect.bottom())],
                    Stroke::new(1.0_f32, Color32::from_rgb(88, 102, 125)),
                );
            }

            // Render monochrome waveform inside [cx0..cx1]
            let clip_wave_color = if clip.muted {
                Color32::from_rgb(86, 94, 108)
            } else {
                wave_color
            };
            let vzoom = state.vertical_zoom;
            if state.samples_per_px < 2.0 {
                // DEEP ZOOM: Direct sample-to-sample straight polyline (ZERO smoothing — every breath & letter sharp!)
                let start_tl = state
                    .x_to_sample(cx0, rect.left())
                    .max(clip.timeline_start);
                let end_tl = (state.x_to_sample(cx1, rect.left()) + 2)
                    .min(clip.timeline_end());
                let count = end_tl.saturating_sub(start_tl) as usize;
                let mut pts = Vec::with_capacity(count);
                for tl in start_tl..end_tl {
                    let rel = tl - clip.timeline_start;
                    let src_idx = (clip.source_offset + rel) as usize;
                    let mut s = clip.source.sample_mono_view(src_idx) * clip.gain_linear;
                    // Apply clip fade-in / fade-out envelope (curved or linear)
                    s *= clip.fade_gain_at_rel(rel);
                    let auto_g = track.automation.gain_at(tl) * track_vol;
                    let amp = (s * auto_g * vzoom).clamp(-1.0, 1.0);
                    let x = state.sample_to_x(tl, rect.left());
                    let y = mid_y - amp * half_h;
                    pts.push(Pos2::new(x, y));
                }
                if pts.len() >= 2 {
                    p.add(Shape::line(pts.clone(), Stroke::new(1.15_f32, clip_wave_color)));
                    if state.samples_per_px < 0.25 {
                        for pt in &pts {
                            p.rect_filled(
                                Rect::from_center_size(*pt, Vec2::splat(2.5)),
                                Rounding::ZERO,
                                clip_wave_color,
                            );
                        }
                    }
                }
            } else {
                // Jutel QEP-style clean, solid, 100% symmetric peak envelope (ZERO smoothing, razor-sharp breaths & words!)
                let px_start = cx0.floor() as i32;
                let px_end = cx1.ceil() as i32;

                for px_i in px_start..=px_end {
                    let px_f = px_i as f32;
                    let tl0 = state.x_to_sample(px_f, rect.left());
                    let tl1 = state.x_to_sample(px_f + 1.0, rect.left()).max(tl0 + 1);
                    let c_tl0 = tl0.max(clip.timeline_start);
                    let c_tl1 = tl1.min(clip.timeline_end());
                    if c_tl1 <= c_tl0 {
                        continue;
                    }
                    let src0 = (clip.source_offset + (c_tl0 - clip.timeline_start)) as usize;
                    let src1 = (clip.source_offset + (c_tl1 - clip.timeline_start)) as usize;
                    let pk = clip.source.peaks.query_range(
                        &clip.source.left,
                        clip.source.right.as_deref(),
                        src0,
                        src1,
                    );

                    let tl_mid = (c_tl0 + c_tl1) / 2;
                    let fade_g = clip.fade_gain_at_rel(tl_mid.saturating_sub(clip.timeline_start));
                    let auto_g =
                        track.automation.gain_at(tl_mid) * track_vol * clip.gain_linear * fade_g * vzoom;

                    // Symmetric peak envelope: identical height above and below center line (mono & stereo!)
                    let env = pk.max.abs().max(pk.min.abs());
                    let amp = (env * auto_g).clamp(0.0, 1.0);
                    let bar_half = (amp * half_h).max(0.5);
                    let y_top = mid_y - bar_half;
                    let y_bot = mid_y + bar_half;
                    p.rect_filled(
                        Rect::from_min_max(Pos2::new(px_f, y_top), Pos2::new(px_f + 1.0, y_bot)),
                        Rounding::ZERO,
                        clip_wave_color,
                    );
                }
            }

            Some((clip.id, hdr_rect, clip_full_rect, clip.timeline_start, clip.timeline_end()))
        })
        .collect();

    // Live Recording Waveform Overlay (real-time symmetric incoming audio, scaled cleanly by input_sr!)
    if let Some(rec) = live_rec {
        if !rec.samples.is_empty() {
            let proj_sr_f = project.sample_rate.max(1) as f64;
            let in_sr_f = rec.input_sr.max(1) as f64;
            let proj_len = ((rec.samples.len() as f64) * proj_sr_f / in_sr_f).round() as u64;
            let rec_end = rec.start_sample + proj_len;
            let rx0 = state.sample_to_x(rec.start_sample, rect.left()).max(rect.left());
            let rx1 = state.sample_to_x(rec_end, rect.left()).min(rect.right());
            if rx1 > rx0 {
                p.rect_filled(
                    Rect::from_min_max(Pos2::new(rx0, rect.top() + 1.0), Pos2::new(rx1, rect.bottom() - 1.0)),
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(210, 40, 40, 45),
                );
                let live_wave_col = Color32::from_rgb(255, 228, 228);
                let scale_in = in_sr_f / proj_sr_f;
                for px_i in (rx0.floor() as i32)..=(rx1.ceil() as i32) {
                    let px_f = px_i as f32;
                    let tl0 = state.x_to_sample(px_f, rect.left());
                    let tl1 = state.x_to_sample(px_f + 1.0, rect.left()).max(tl0 + 1);
                    let i0 = ((tl0.saturating_sub(rec.start_sample) as f64) * scale_in).floor() as usize;
                    let i1 = (((tl1.saturating_sub(rec.start_sample) as f64) * scale_in).ceil() as usize)
                        .max(i0 + 1)
                        .min(rec.samples.len());
                    if i1 <= i0 || i0 >= rec.samples.len() {
                        continue;
                    }
                    let mut env = 0.0_f32;
                    for &s in &rec.samples[i0..i1] {
                        env = env.max(s.abs());
                    }
                    let bar_half = ((env * state.vertical_zoom).clamp(0.0, 1.0) * half_h).max(0.5);
                    p.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(px_f, mid_y - bar_half),
                            Pos2::new(px_f + 1.0, mid_y + bar_half),
                        ),
                        Rounding::ZERO,
                        live_wave_col,
                    );
                }
            }
        }
    }

    // Transparent dashed horizontal center symmetry line (simetrala) across the middle of the waveform!
    draw_dashed_center_axis(&p, rect.left(), rect.right(), mid_y, &clip_header_rects);

    // -------------------------------------------------------------------------
    // Logic-Style Per-Clip Fade In / Fade Out Corner Handles & Bendable Curves
    // -------------------------------------------------------------------------
    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    let press_origin = ui.input(|i| i.pointer.press_origin());

    let wave_top = wave_area.top();
    let wave_bot = wave_area.bottom();
    let wave_h = (wave_bot - wave_top).max(12.0);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum FadeHit {
        InHandle(u64),
        OutHandle(u64),
        InCurve(u64),
        OutCurve(u64),
    }

    struct ClipFadeGeom {
        clip_id: u64,
        x0: f32,
        x1: f32,
        fade_in_x: f32,
        fade_out_x: f32,
        fade_in_samples: u64,
        fade_out_samples: u64,
        fade_in_curve: f32,
        fade_out_curve: f32,
        in_handle: Pos2,
        out_handle: Pos2,
    }

    let fade_geoms: Vec<ClipFadeGeom> = project.tracks[t_idx]
        .clips
        .iter()
        .filter_map(|clip| {
            let x0 = state.sample_to_x(clip.timeline_start, rect.left());
            let x1 = state.sample_to_x(clip.timeline_end(), rect.left());
            if x1 < rect.left() - 12.0 || x0 > rect.right() + 12.0 || (x1 - x0) < 16.0 {
                return None;
            }
            let fade_in_x = state
                .sample_to_x(clip.timeline_start + clip.fade_in_samples, rect.left())
                .clamp(x0, x1);
            let fade_out_x = state
                .sample_to_x(clip.timeline_end().saturating_sub(clip.fade_out_samples), rect.left())
                .clamp(x0, x1);
            let in_handle = Pos2::new(
                if clip.fade_in_samples > 0 {
                    fade_in_x.max(x0 + 5.0)
                } else {
                    x0 + 5.0
                },
                wave_top + 5.0,
            );
            let out_handle = Pos2::new(
                if clip.fade_out_samples > 0 {
                    fade_out_x.min(x1 - 5.0)
                } else {
                    x1 - 5.0
                },
                wave_top + 5.0,
            );
            Some(ClipFadeGeom {
                clip_id: clip.id,
                x0,
                x1,
                fade_in_x,
                fade_out_x,
                fade_in_samples: clip.fade_in_samples,
                fade_out_samples: clip.fade_out_samples,
                fade_in_curve: clip.fade_in_curve,
                fade_out_curve: clip.fade_out_curve,
                in_handle,
                out_handle,
            })
        })
        .collect();

    const FADE_HANDLE_HIT_RADIUS: f32 = 10.5;
    const FADE_CURVE_HIT_DIST: f32 = 9.0;

    let find_fade_hit = |query: Pos2| -> Option<FadeHit> {
        // 1) Top-left / top-right corner handles take priority over fade lines
        let mut best_handle: Option<(FadeHit, f32)> = None;
        for g in &fade_geoms {
            if g.in_handle.x >= rect.left() - 8.0 && g.in_handle.x <= rect.right() + 8.0 {
                let d = query.distance(g.in_handle);
                if d <= FADE_HANDLE_HIT_RADIUS
                    && best_handle.map(|(_, bd)| d < bd).unwrap_or(true)
                {
                    best_handle = Some((FadeHit::InHandle(g.clip_id), d));
                }
            }
            if g.out_handle.x >= rect.left() - 8.0 && g.out_handle.x <= rect.right() + 8.0 {
                let d = query.distance(g.out_handle);
                if d <= FADE_HANDLE_HIT_RADIUS
                    && best_handle.map(|(_, bd)| d < bd).unwrap_or(true)
                {
                    best_handle = Some((FadeHit::OutHandle(g.clip_id), d));
                }
            }
        }
        if let Some((hit, _)) = best_handle {
            return Some(hit);
        }

        // 2) Fade curve lines (drag up/down to bend Linear <-> Concave <-> Convex)
        let mut best_curve: Option<(FadeHit, f32)> = None;
        for g in &fade_geoms {
            let in_w = g.fade_in_x - g.x0;
            if g.fade_in_samples > 0
                && in_w >= 8.0
                && query.x >= g.x0 + 2.0
                && query.x <= g.fade_in_x - 2.0
            {
                let u = ((query.x - g.x0) / in_w).clamp(0.0, 1.0);
                let cy = wave_bot - eval_fade_curve(u, g.fade_in_curve) * wave_h;
                let dy = (query.y - cy).abs();
                if dy <= FADE_CURVE_HIT_DIST
                    && best_curve.map(|(_, bd)| dy < bd).unwrap_or(true)
                {
                    best_curve = Some((FadeHit::InCurve(g.clip_id), dy));
                }
            }

            let out_w = g.x1 - g.fade_out_x;
            if g.fade_out_samples > 0
                && out_w >= 8.0
                && query.x >= g.fade_out_x + 2.0
                && query.x <= g.x1 - 2.0
            {
                let u = ((g.x1 - query.x) / out_w).clamp(0.0, 1.0);
                let cy = wave_bot - eval_fade_curve(u, g.fade_out_curve) * wave_h;
                let dy = (query.y - cy).abs();
                if dy <= FADE_CURVE_HIT_DIST
                    && best_curve.map(|(_, bd)| dy < bd).unwrap_or(true)
                {
                    best_curve = Some((FadeHit::OutCurve(g.clip_id), dy));
                }
            }
        }
        best_curve.map(|(hit, _)| hit)
    };

    let hovered_fade = pointer_pos.and_then(&find_fade_hit);

    // Draw Logic-style shaded fade wedges, curved lines, and clearly visible top corner handles
    let sr_f = project.sample_rate.max(1) as f32;
    for g in &fade_geoms {
        let drag_in_len = matches!(
            state.drag_mode,
            DragMode::FadeInLength { track, clip_id } if track == t_idx && clip_id == g.clip_id
        );
        let drag_out_len = matches!(
            state.drag_mode,
            DragMode::FadeOutLength { track, clip_id } if track == t_idx && clip_id == g.clip_id
        );
        let drag_in_curve = matches!(
            state.drag_mode,
            DragMode::FadeInCurve { track, clip_id, .. } if track == t_idx && clip_id == g.clip_id
        );
        let drag_out_curve = matches!(
            state.drag_mode,
            DragMode::FadeOutCurve { track, clip_id, .. } if track == t_idx && clip_id == g.clip_id
        );

        let hov_in_h = hovered_fade == Some(FadeHit::InHandle(g.clip_id)) || drag_in_len;
        let hov_out_h = hovered_fade == Some(FadeHit::OutHandle(g.clip_id)) || drag_out_len;
        let hov_in_c = hovered_fade == Some(FadeHit::InCurve(g.clip_id)) || drag_in_curve;
        let hov_out_c = hovered_fade == Some(FadeHit::OutCurve(g.clip_id)) || drag_out_curve;

        // --- Fade In shaded region & bendable curve ---
        let in_w = g.fade_in_x - g.x0;
        if g.fade_in_samples > 0 && in_w >= 2.0 {
            const STEPS: usize = 24;
            let mut curve_pts = Vec::with_capacity(STEPS + 1);
            for i in 0..=STEPS {
                let u = i as f32 / STEPS as f32;
                let x = g.x0 + u * in_w;
                let y = wave_bot - eval_fade_curve(u, g.fade_in_curve) * wave_h;
                curve_pts.push(Pos2::new(x, y));
            }
            // Shaded attenuated wedge above the fade curve
            let shade_col = if hov_in_c || hov_in_h {
                Color32::from_rgba_unmultiplied(245, 195, 70, 42)
            } else {
                Color32::from_rgba_unmultiplied(15, 20, 30, 120)
            };
            for seg in curve_pts.windows(2) {
                let a = seg[0];
                let b = seg[1];
                p.add(Shape::convex_polygon(
                    vec![
                        Pos2::new(a.x, wave_top),
                        Pos2::new(b.x, wave_top),
                        b,
                        a,
                    ],
                    shade_col,
                    Stroke::NONE,
                ));
            }
            let line_col = if hov_in_c || hov_in_h {
                Color32::from_rgb(255, 224, 96)
            } else {
                Color32::from_rgb(235, 190, 78)
            };
            p.add(Shape::line(
                curve_pts.clone(),
                Stroke::new(if hov_in_c { 2.4_f32 } else { 1.7_f32 }, line_col),
            ));
            if hov_in_c {
                let mid = curve_pts[STEPS / 2];
                p.circle_filled(mid, 4.5, Color32::from_rgb(255, 232, 110));
                p.circle_stroke(mid, 4.5, Stroke::new(1.0_f32, Color32::BLACK));
                let pct = (g.fade_in_curve * 100.0).round() as i32;
                let lbl = if pct.abs() <= 2 {
                    "Curve: Linear".to_string()
                } else if pct > 0 {
                    format!("Curve: +{}% (Convex)", pct)
                } else {
                    format!("Curve: {}% (Concave)", pct)
                };
                p.text(
                    Pos2::new(mid.x + 10.0, (mid.y - 10.0).max(wave_top + 8.0)),
                    egui::Align2::LEFT_CENTER,
                    lbl,
                    FontId::monospace(9.5),
                    Color32::from_rgb(255, 235, 130),
                );
            }
        }

        // --- Fade Out shaded region & bendable curve ---
        let out_w = g.x1 - g.fade_out_x;
        if g.fade_out_samples > 0 && out_w >= 2.0 {
            const STEPS: usize = 24;
            let mut curve_pts = Vec::with_capacity(STEPS + 1);
            for i in 0..=STEPS {
                let frac = i as f32 / STEPS as f32;
                let u = 1.0 - frac; // 1.0 at fade_out_x -> 0.0 at clip end x1
                let x = g.fade_out_x + frac * out_w;
                let y = wave_bot - eval_fade_curve(u, g.fade_out_curve) * wave_h;
                curve_pts.push(Pos2::new(x, y));
            }
            let shade_col = if hov_out_c || hov_out_h {
                Color32::from_rgba_unmultiplied(245, 195, 70, 42)
            } else {
                Color32::from_rgba_unmultiplied(15, 20, 30, 120)
            };
            for seg in curve_pts.windows(2) {
                let a = seg[0];
                let b = seg[1];
                p.add(Shape::convex_polygon(
                    vec![
                        Pos2::new(a.x, wave_top),
                        Pos2::new(b.x, wave_top),
                        b,
                        a,
                    ],
                    shade_col,
                    Stroke::NONE,
                ));
            }
            let line_col = if hov_out_c || hov_out_h {
                Color32::from_rgb(255, 224, 96)
            } else {
                Color32::from_rgb(235, 190, 78)
            };
            p.add(Shape::line(
                curve_pts.clone(),
                Stroke::new(if hov_out_c { 2.4_f32 } else { 1.7_f32 }, line_col),
            ));
            if hov_out_c {
                let mid = curve_pts[STEPS / 2];
                p.circle_filled(mid, 4.5, Color32::from_rgb(255, 232, 110));
                p.circle_stroke(mid, 4.5, Stroke::new(1.0_f32, Color32::BLACK));
                let pct = (g.fade_out_curve * 100.0).round() as i32;
                let lbl = if pct.abs() <= 2 {
                    "Curve: Linear".to_string()
                } else if pct > 0 {
                    format!("Curve: +{}% (Convex)", pct)
                } else {
                    format!("Curve: {}% (Concave)", pct)
                };
                p.text(
                    Pos2::new(mid.x - 10.0, (mid.y - 10.0).max(wave_top + 8.0)),
                    egui::Align2::RIGHT_CENTER,
                    lbl,
                    FontId::monospace(9.5),
                    Color32::from_rgb(255, 235, 130),
                );
            }
        }

        // --- Clearly Visible Top-Left Fade In Corner Handle ---
        if g.in_handle.x >= rect.left() - 6.0 && g.in_handle.x <= rect.right() + 6.0 {
            let sz = if hov_in_h { 5.5 } else { 4.2 };
            let c = g.in_handle;
            if hov_in_h {
                p.circle_filled(c, 9.5, Color32::from_rgba_unmultiplied(255, 215, 70, 55));
            }
            // Crisp corner wedge pip (pointing right = drag right for Fade In)
            let fill = if hov_in_h {
                Color32::from_rgb(255, 235, 110)
            } else if g.fade_in_samples > 0 {
                Color32::from_rgb(245, 195, 65)
            } else {
                Color32::from_rgb(215, 224, 238)
            };
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - sz, c.y - sz),
                    Pos2::new(c.x + sz, c.y - sz),
                    Pos2::new(c.x - sz, c.y + sz),
                ],
                fill,
                Stroke::new(1.0_f32, Color32::from_rgb(14, 18, 26)),
            ));
            if hov_in_h {
                let dur = g.fade_in_samples as f32 / sr_f;
                p.text(
                    Pos2::new(c.x + 9.0, c.y + 1.0),
                    egui::Align2::LEFT_CENTER,
                    format!("Fade In: {:.2}s", dur),
                    FontId::monospace(9.5),
                    Color32::from_rgb(255, 235, 130),
                );
            }
        }

        // --- Clearly Visible Top-Right Fade Out Corner Handle ---
        if g.out_handle.x >= rect.left() - 6.0 && g.out_handle.x <= rect.right() + 6.0 {
            let sz = if hov_out_h { 5.5 } else { 4.2 };
            let c = g.out_handle;
            if hov_out_h {
                p.circle_filled(c, 9.5, Color32::from_rgba_unmultiplied(255, 215, 70, 55));
            }
            // Mirrored corner wedge pip (pointing left = drag left for Fade Out)
            let fill = if hov_out_h {
                Color32::from_rgb(255, 235, 110)
            } else if g.fade_out_samples > 0 {
                Color32::from_rgb(245, 195, 65)
            } else {
                Color32::from_rgb(215, 224, 238)
            };
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - sz, c.y - sz),
                    Pos2::new(c.x + sz, c.y - sz),
                    Pos2::new(c.x + sz, c.y + sz),
                ],
                fill,
                Stroke::new(1.0_f32, Color32::from_rgb(14, 18, 26)),
            ));
            if hov_out_h {
                let dur = g.fade_out_samples as f32 / sr_f;
                p.text(
                    Pos2::new(c.x - 9.0, c.y + 1.0),
                    egui::Align2::RIGHT_CENTER,
                    format!("Fade Out: {:.2}s", dur),
                    FontId::monospace(9.5),
                    Color32::from_rgb(255, 235, 130),
                );
            }
        }
    }

    // -------------------------------------------------------------------------
    // Bottom-Left & Bottom-Right Clip Shrink-Resize / Trim Corner Handles!
    // -------------------------------------------------------------------------
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TrimHit {
        Start(u64),
        End(u64),
    }

    struct ClipTrimGeom {
        clip_id: u64,
        left_handle: Pos2,
        right_handle: Pos2,
    }

    let trim_geoms: Vec<ClipTrimGeom> = project.tracks[t_idx]
        .clips
        .iter()
        .filter_map(|clip| {
            let x0 = state.sample_to_x(clip.timeline_start, rect.left());
            let x1 = state.sample_to_x(clip.timeline_end(), rect.left());
            if x1 < rect.left() - 12.0 || x0 > rect.right() + 12.0 || (x1 - x0) < 16.0 {
                return None;
            }
            Some(ClipTrimGeom {
                clip_id: clip.id,
                left_handle: Pos2::new(x0 + 6.0, wave_bot - 6.0),
                right_handle: Pos2::new(x1 - 6.0, wave_bot - 6.0),
            })
        })
        .collect();

    const TRIM_HANDLE_HIT_RADIUS: f32 = 11.0;
    let find_trim_hit = |query: Pos2| -> Option<TrimHit> {
        let mut best: Option<(TrimHit, f32)> = None;
        for g in &trim_geoms {
            if g.left_handle.x >= rect.left() - 8.0 && g.left_handle.x <= rect.right() + 8.0 {
                let d = query.distance(g.left_handle);
                if d <= TRIM_HANDLE_HIT_RADIUS && best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((TrimHit::Start(g.clip_id), d));
                }
            }
            if g.right_handle.x >= rect.left() - 8.0 && g.right_handle.x <= rect.right() + 8.0 {
                let d = query.distance(g.right_handle);
                if d <= TRIM_HANDLE_HIT_RADIUS && best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((TrimHit::End(g.clip_id), d));
                }
            }
        }
        best.map(|(h, _)| h)
    };

    let hovered_trim = pointer_pos.and_then(&find_trim_hit);

    for g in &trim_geoms {
        let hov_l = hovered_trim == Some(TrimHit::Start(g.clip_id))
            || matches!(state.drag_mode, DragMode::TrimClipStart { track, clip_id } if track == t_idx && clip_id == g.clip_id);
        let hov_r = hovered_trim == Some(TrimHit::End(g.clip_id))
            || matches!(state.drag_mode, DragMode::TrimClipEnd { track, clip_id } if track == t_idx && clip_id == g.clip_id);

        // Bottom-left trim corner bracket/wedge
        if g.left_handle.x >= rect.left() - 6.0 && g.left_handle.x <= rect.right() + 6.0 {
            let c = g.left_handle;
            let sz = if hov_l { 5.8 } else { 4.4 };
            if hov_l {
                p.circle_filled(c, 10.0, Color32::from_rgba_unmultiplied(72, 215, 255, 58));
            }
            let fill = if hov_l {
                Color32::from_rgb(100, 232, 255)
            } else {
                Color32::from_rgb(140, 200, 235)
            };
            // Bottom-left right-triangle pointing into clip (clear visual trim handle!)
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - sz, c.y + sz),
                    Pos2::new(c.x + sz, c.y + sz),
                    Pos2::new(c.x - sz, c.y - sz),
                ],
                fill,
                Stroke::new(1.0_f32, Color32::from_rgb(14, 18, 26)),
            ));
            if hov_l {
                p.text(
                    Pos2::new(c.x + 9.0, c.y - 2.0),
                    egui::Align2::LEFT_CENTER,
                    "Trim Start ←→",
                    FontId::monospace(9.0),
                    Color32::from_rgb(130, 235, 255),
                );
            }
        }

        // Bottom-right trim corner bracket/wedge
        if g.right_handle.x >= rect.left() - 6.0 && g.right_handle.x <= rect.right() + 6.0 {
            let c = g.right_handle;
            let sz = if hov_r { 5.8 } else { 4.4 };
            if hov_r {
                p.circle_filled(c, 10.0, Color32::from_rgba_unmultiplied(72, 215, 255, 58));
            }
            let fill = if hov_r {
                Color32::from_rgb(100, 232, 255)
            } else {
                Color32::from_rgb(140, 200, 235)
            };
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - sz, c.y + sz),
                    Pos2::new(c.x + sz, c.y + sz),
                    Pos2::new(c.x + sz, c.y - sz),
                ],
                fill,
                Stroke::new(1.0_f32, Color32::from_rgb(14, 18, 26)),
            ));
            if hov_r {
                p.text(
                    Pos2::new(c.x - 9.0, c.y - 2.0),
                    egui::Align2::RIGHT_CENTER,
                    "←→ Trim End",
                    FontId::monospace(9.0),
                    Color32::from_rgb(130, 235, 255),
                );
            }
        }
    }

    // -------------------------------------------------------------------------
    // Pro Tools-Style Volume Automation Line + Breakpoint Dots (ABSOLUTE HIT PRIORITY!)
    // -------------------------------------------------------------------------
    const AUTO_POINT_HIT_RADIUS: f32 = 13.0;

    // Precompute screen centers of all automation points on this track for exact nearest-point hit-testing
    let compute_auto_centers = |st: &TimelineState, pts: &[crate::model::AutomationPoint]| -> Vec<(usize, Pos2, f32)> {
        if !st.show_automation {
            return Vec::new();
        }
        pts.iter()
            .enumerate()
            .filter_map(|(idx, ap)| {
                let x = st.sample_to_x(ap.sample, rect.left());
                if x < rect.left() - AUTO_POINT_HIT_RADIUS
                    || x > rect.right() + AUTO_POINT_HIT_RADIUS
                {
                    return None;
                }
                let y = db_to_y(ap.db, rect);
                Some((idx, Pos2::new(x, y), ap.db))
            })
            .collect()
    };

    let mut auto_centers = compute_auto_centers(state, &project.tracks[t_idx].automation.points);

    // IMMEDIATE PRE-PAINT modifier-click handling on automation dots:
    // Executes BEFORE painting a single pixel of the automation curve/dots so
    // `Control/Ctrl + Click` (instant 0.0 dB reset) and `Option/Alt + Click` (instant delete)
    // take effect visually AND audibly on the exact frame of mouse-down (0ms lag, no mouse move needed!).
    let mut handled_auto_mod_press = false;
    if state.show_automation && !state.auto_mod_click_consumed {
        let (live_ctrl, live_alt) = live_os_ctrl_alt();
        let (ev_hit, any_prim, any_sec, mods_now, fallback_pos) = ui.input(|i| {
            let mut found_ev: Option<(Pos2, bool, bool)> = None;
            for ev in &i.events {
                if let egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                } = ev
                {
                    let is_prim = *button == egui::PointerButton::Primary;
                    let is_sec = *button == egui::PointerButton::Secondary;
                    let c = modifiers.ctrl || i.modifiers.ctrl || live_ctrl;
                    let a = modifiers.alt || i.modifiers.alt || live_alt;
                    if (a && is_prim) || (c && (is_prim || (cfg!(target_os = "macos") && is_sec))) {
                        found_ev = Some((*pos, a, c));
                        break;
                    }
                }
            }
            (
                found_ev,
                i.pointer.primary_pressed() || i.pointer.primary_down(),
                cfg!(target_os = "macos")
                    && (i.pointer.secondary_pressed() || i.pointer.secondary_down()),
                i.modifiers,
                i.pointer
                    .press_origin()
                    .or(i.pointer.hover_pos())
                    .or(i.pointer.latest_pos()),
            )
        });

        let c_now = mods_now.ctrl || live_ctrl;
        let a_now = mods_now.alt || live_alt;
        let trigger = ev_hit.or_else(|| {
            if (a_now && any_prim) || (c_now && (any_prim || any_sec)) {
                fallback_pos.map(|p| (p, a_now, c_now))
            } else {
                None
            }
        });

        if let Some((hit_pos, do_alt, do_ctrl)) = trigger {
            if clip_rect.contains(hit_pos) {
                let hit_pidx = auto_centers
                    .iter()
                    .filter_map(|&(idx, center, _)| {
                        let d = hit_pos.distance(center);
                        if d <= AUTO_POINT_HIT_RADIUS {
                            Some((idx, d))
                        } else {
                            None
                        }
                    })
                    .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(idx, _)| idx);

                if let Some(pidx) = hit_pidx {
                    state.pending_play_seek = None;
                    state.drag_mode = DragMode::None;
                    state.auto_mod_click_consumed = true;
                    state.suppress_context_menu = true;
                    project.focused_track = t_idx;
                    if do_alt {
                        project.push_undo();
                        project.tracks[t_idx].automation.remove_point_index(pidx);
                        state.selected_auto_points = None;
                        actions.push(TimelineAction::GraphChanged);
                    } else if do_ctrl {
                        if let Some(ap) = project.tracks[t_idx].automation.points.get(pidx) {
                            if ap.db.abs() > 0.005 {
                                project.push_undo();
                                project.tracks[t_idx].automation.points[pidx].db = 0.0;
                                actions.push(TimelineAction::GraphChanged);
                            }
                        }
                        state.selected_auto_points = Some((t_idx, vec![pidx]));
                    }
                    // Immediately recompute centers BEFORE painting so the dot updates on THIS exact frame!
                    auto_centers =
                        compute_auto_centers(state, &project.tracks[t_idx].automation.points);
                    ui.ctx().request_repaint();
                    handled_auto_mod_press = true;
                }
            }
        }
    }

    let find_nearest_auto_point = |query: Pos2| -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for &(idx, center, _) in &auto_centers {
            let d = query.distance(center);
            if d <= AUTO_POINT_HIT_RADIUS {
                if best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((idx, d));
                }
            }
        }
        best.map(|(idx, _)| idx)
    };

    let hovered_auto_point = pointer_pos.and_then(&find_nearest_auto_point);

    if state.show_automation {
        // 0 dB reference line (transparent blue)
        let y_zero = db_to_y(0.0, rect);
        p.line_segment(
            [Pos2::new(rect.left(), y_zero), Pos2::new(rect.right(), y_zero)],
            Stroke::new(0.75_f32, Color32::from_rgba_unmultiplied(70, 165, 230, 55)),
        );
        p.text(
            Pos2::new(rect.right() - 4.0, y_zero - 2.0),
            egui::Align2::RIGHT_BOTTOM,
            "0 dB",
            FontId::monospace(8.0),
            Color32::from_rgba_unmultiplied(90, 180, 240, 110),
        );

        // -9 dBFS broadcast reference line (transparent yellow — shown ONLY at 1x waveform zoom!)
        if state.vertical_zoom <= 1.01 {
            let y_minus9 = db_to_y(-9.0, rect);
            p.line_segment(
                [Pos2::new(rect.left(), y_minus9), Pos2::new(rect.right(), y_minus9)],
                Stroke::new(0.85_f32, Color32::from_rgba_unmultiplied(245, 215, 55, 75)),
            );
            p.text(
                Pos2::new(rect.right() - 4.0, y_minus9 + 1.0),
                egui::Align2::RIGHT_TOP,
                "-9 dB",
                FontId::monospace(8.0),
                Color32::from_rgba_unmultiplied(245, 215, 65, 130),
            );
        }

        let auto_col = if is_focused {
            Color32::from_rgb(56, 190, 248)
        } else {
            Color32::from_rgba_unmultiplied(56, 190, 248, 130)
        };

        let pts = &project.tracks[t_idx].automation.points;
        if pts.is_empty() {
            p.line_segment(
                [Pos2::new(rect.left(), y_zero), Pos2::new(rect.right(), y_zero)],
                Stroke::new(1.5_f32, auto_col),
            );
        } else {
            let mut line_pts = Vec::with_capacity(pts.len() + 2);
            let first_y = db_to_y(pts[0].db, rect);
            line_pts.push(Pos2::new(rect.left(), first_y));
            for ap in pts {
                let x = state.sample_to_x(ap.sample, rect.left());
                let y = db_to_y(ap.db, rect);
                line_pts.push(Pos2::new(x, y));
            }
            let last_y = db_to_y(pts.last().unwrap().db, rect);
            line_pts.push(Pos2::new(rect.right(), last_y));
            p.add(Shape::line(line_pts, Stroke::new(1.75_f32, auto_col)));

            // Draw breakpoint dots with clear hover/drag lock halo & Cmd+Drag multi-select highlight!
            for &(idx, center, db) in &auto_centers {
                let is_hovered = hovered_auto_point == Some(idx);
                let is_auto_sel = state
                    .selected_auto_points
                    .as_ref()
                    .map(|(st, idxs)| *st == t_idx && idxs.contains(&idx))
                    .unwrap_or(false);
                let is_dragging = matches!(
                    state.drag_mode,
                    DragMode::MoveAutoPoint { track, point_idx } if track == t_idx && point_idx == idx
                ) || (is_auto_sel
                    && matches!(
                        state.drag_mode,
                        DragMode::MoveAutoPointsGroup { track, .. } if track == t_idx
                    ));
                if is_hovered || is_dragging || is_auto_sel {
                    // Unmistakable visual target halo showing point lock / selection
                    p.circle_filled(
                        center,
                        10.5,
                        if is_auto_sel {
                            Color32::from_rgba_unmultiplied(250, 210, 60, 52)
                        } else {
                            Color32::from_rgba_unmultiplied(56, 190, 248, 45)
                        },
                    );
                    p.circle_stroke(
                        center,
                        10.5,
                        Stroke::new(
                            1.2_f32,
                            if is_auto_sel {
                                Color32::from_rgb(255, 225, 85)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 225, 90, 175)
                            },
                        ),
                    );
                }
                let radius = if is_hovered || is_dragging || is_auto_sel {
                    5.8
                } else {
                    4.2
                };
                p.circle_filled(
                    center,
                    radius,
                    if is_dragging || is_auto_sel {
                        Color32::from_rgb(255, 225, 90)
                    } else if is_hovered {
                        Color32::from_rgb(130, 225, 255)
                    } else {
                        auto_col
                    },
                );
                p.circle_stroke(center, radius, Stroke::new(1.0_f32, Color32::from_rgb(12, 16, 22)));

                if is_hovered || is_dragging {
                    let db_txt = if db <= MIN_DB + 0.5 {
                        "-∞ dB".to_string()
                    } else {
                        format!("{:+.1} dB", db)
                    };
                    let tip_pos = Pos2::new(center.x + 12.0, (center.y - 12.0).max(rect.top() + 18.0));
                    p.text(
                        tip_pos,
                        egui::Align2::LEFT_CENTER,
                        db_txt,
                        FontId::monospace(10.0),
                        Color32::from_rgb(255, 235, 130),
                    );
                }
            }
        }

        // Draw Cmd/Ctrl + Drag marquee box for selecting automation points
        if let DragMode::BoxSelectAuto {
            track,
            start_pos,
            cur_pos,
        } = state.drag_mode
        {
            if track == t_idx {
                let box_rect = Rect::from_two_pos(start_pos, cur_pos).intersect(rect);
                p.rect_filled(
                    box_rect,
                    Rounding::same(2.0),
                    Color32::from_rgba_unmultiplied(56, 190, 248, 42),
                );
                p.rect_stroke(
                    box_rect,
                    Rounding::same(2.0),
                    Stroke::new(1.3_f32, Color32::from_rgb(120, 220, 255)),
                );
            }
        }
    }

    // -------------------------------------------------------------------------
    // Track Canvas Interactions — Automation Points ALWAYS Have Absolute Priority!
    // -------------------------------------------------------------------------
    let resp = ui.interact(
        clip_rect,
        ui.id().with(("track_canvas", t_idx)),
        Sense::click_and_drag(),
    );

    let mods = ui.input(|i| i.modifiers);

    let hovered_fx_clip = pointer_pos.and_then(|pos| {
        clip_fx_rects
            .iter()
            .find(|(_, r)| r.contains(pos))
            .map(|&(cid, _)| cid)
    });

    // Visual cursor feedback (FX button > automation point > fade handle/curve > trim corner > clip drag!)
    if hovered_fx_clip.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    } else if hovered_auto_point.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    } else if let Some(fh) = hovered_fade {
        match fh {
            FadeHit::InHandle(_) | FadeHit::OutHandle(_) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            FadeHit::InCurve(_) | FadeHit::OutCurve(_) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
        }
    } else if hovered_trim.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    } else if let Some(pos) = pointer_pos {
        let over_clip_hdr = clip_header_rects.iter().any(|(_, hdr, _, _, _)| hdr.contains(pos));
        let over_clip_shift =
            mods.shift && clip_header_rects.iter().any(|(_, _, full, _, _)| full.contains(pos));
        if over_clip_hdr || over_clip_shift {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
    }

    // Check press_origin FIRST so fast drags/clicks never slip off an automation dot, fade, or trim handle!
    let press_fx_clip = press_origin
        .or_else(|| resp.interact_pointer_pos())
        .and_then(|pos| {
            clip_fx_rects
                .iter()
                .find(|(_, r)| r.contains(pos))
                .map(|&(cid, _)| cid)
        });
    let press_auto_point = press_origin
        .or_else(|| resp.interact_pointer_pos())
        .and_then(&find_nearest_auto_point);
    let press_fade_hit = press_origin
        .or_else(|| resp.interact_pointer_pos())
        .and_then(&find_fade_hit);
    let press_trim_hit = press_origin
        .or_else(|| resp.interact_pointer_pos())
        .and_then(&find_trim_hit);

    // Immediate clicks on clip header `FX` button:
    // - Left-click: open Clip-Based Processing window (Pan, EQ, CMP, DLY, RVB)
    // - Right-click: toggle Clip FX ON / Bypassed immediately (without opening context menu!)
    let primary_just_pressed = ui.input(|i| i.pointer.primary_pressed());
    let secondary_just_pressed = ui.input(|i| i.pointer.secondary_pressed());
    let mut handled_fx_right_click = false;
    if !handled_auto_mod_press && !state.auto_mod_click_consumed {
        if primary_just_pressed {
            if let Some(fx_cid) = pointer_pos.and_then(|pos| {
                clip_fx_rects
                    .iter()
                    .find(|(_, r)| r.contains(pos))
                    .map(|&(cid, _)| cid)
            }) {
                state.pending_play_seek = None;
                state.drag_mode = DragMode::None;
                state.selected_clip = Some((t_idx, fx_cid));
                project.focused_track = t_idx;
                actions.push(TimelineAction::OpenClipFx {
                    track_idx: t_idx,
                    clip_id: fx_cid,
                });
                ui.ctx().request_repaint();
                handled_auto_mod_press = true;
            }
        } else if secondary_just_pressed {
            if let Some(fx_cid) = pointer_pos.and_then(|pos| {
                clip_fx_rects
                    .iter()
                    .find(|(_, r)| r.contains(pos))
                    .map(|&(cid, _)| cid)
            }) {
                state.pending_play_seek = None;
                state.drag_mode = DragMode::None;
                state.suppress_context_menu = true;
                state.selected_clip = Some((t_idx, fx_cid));
                project.focused_track = t_idx;
                actions.push(TimelineAction::ToggleClipFx {
                    track_idx: t_idx,
                    clip_id: fx_cid,
                });
                ui.ctx().request_repaint();
                handled_fx_right_click = true;
                handled_auto_mod_press = true;
            }
        }
    }

    // Double-click: delete auto dot, reset fade handle/curve, or add automation point!
    // Cancels any deferred Play-mode seek so Playhead keeps rolling smoothly without jumping back!
    if handled_auto_mod_press || state.auto_mod_click_consumed {
        // Already handled immediately on press above
    } else if resp.double_clicked() {
        state.pending_play_seek = None;
        if let Some(pos) = resp.interact_pointer_pos() {
            if !project.is_track_selected(t_idx) {
                project.select_only_track(t_idx);
            } else {
                project.focused_track = t_idx;
            }
            if state.show_automation && press_auto_point.is_some() {
                if let Some(pidx) = press_auto_point {
                    project.push_undo();
                    project.tracks[t_idx].automation.remove_point_index(pidx);
                    state.selected_auto_points = None;
                    actions.push(TimelineAction::GraphChanged);
                }
            } else if let Some(fh) = press_fade_hit {
                match fh {
                    FadeHit::InHandle(cid) => {
                        if let Some(c) = project.tracks[t_idx].clips.iter().find(|c| c.id == cid) {
                            if c.fade_in_samples > 0 || c.fade_in_curve.abs() > 1e-4 {
                                project.push_undo();
                                if let Some(cm) =
                                    project.tracks[t_idx].clips.iter_mut().find(|c| c.id == cid)
                                {
                                    cm.fade_in_samples = 0;
                                    cm.fade_in_curve = 0.0;
                                    cm.auto_fade_in = false;
                                }
                                actions.push(TimelineAction::GraphChanged);
                            }
                        }
                    }
                    FadeHit::OutHandle(cid) => {
                        if let Some(c) = project.tracks[t_idx].clips.iter().find(|c| c.id == cid) {
                            if c.fade_out_samples > 0 || c.fade_out_curve.abs() > 1e-4 {
                                project.push_undo();
                                if let Some(cm) =
                                    project.tracks[t_idx].clips.iter_mut().find(|c| c.id == cid)
                                {
                                    cm.fade_out_samples = 0;
                                    cm.fade_out_curve = 0.0;
                                    cm.auto_fade_out = false;
                                }
                                actions.push(TimelineAction::GraphChanged);
                            }
                        }
                    }
                    FadeHit::InCurve(cid) => {
                        project.push_undo();
                        if let Some(cm) =
                            project.tracks[t_idx].clips.iter_mut().find(|c| c.id == cid)
                        {
                            cm.fade_in_curve = 0.0;
                        }
                        actions.push(TimelineAction::GraphChanged);
                    }
                    FadeHit::OutCurve(cid) => {
                        project.push_undo();
                        if let Some(cm) =
                            project.tracks[t_idx].clips.iter_mut().find(|c| c.id == cid)
                        {
                            cm.fade_out_curve = 0.0;
                        }
                        actions.push(TimelineAction::GraphChanged);
                    }
                }
            } else if state.show_automation {
                // Place new dot cleanly ON the existing automation line at nearest X (zero kink/shift!)
                let s = state.x_to_sample(pos.x, rect.left());
                let db = project.tracks[t_idx].automation.db_at(s);
                project.push_undo();
                project.tracks[t_idx].automation.set_point(s, db);
                state.selected_auto_points = None;
                actions.push(TimelineAction::GraphChanged);
            }
        }
    } else if resp.clicked() && (mods.command || mods.ctrl) && !mods.alt && state.show_automation {
        if let Some(pos) = resp.interact_pointer_pos() {
            project.focused_track = t_idx;
            if let Some(pidx) = press_auto_point {
                if mods.ctrl {
                    // Control (macOS) / Ctrl (Windows) + Click on dot -> 0.0 dB (fallback if press missed)
                    if let Some(ap) = project.tracks[t_idx].automation.points.get(pidx) {
                        if ap.db.abs() > 0.005 {
                            project.push_undo();
                            project.tracks[t_idx].automation.points[pidx].db = 0.0;
                            actions.push(TimelineAction::GraphChanged);
                        }
                    }
                    state.selected_auto_points = Some((t_idx, vec![pidx]));
                } else {
                    // Cmd+Click on macOS toggles dot in multi-selection
                    match &mut state.selected_auto_points {
                        Some((st, idxs)) if *st == t_idx => {
                            if let Some(p) = idxs.iter().position(|&i| i == pidx) {
                                idxs.remove(p);
                                if idxs.is_empty() {
                                    state.selected_auto_points = None;
                                }
                            } else {
                                idxs.push(pidx);
                            }
                        }
                        _ => {
                            state.selected_auto_points = Some((t_idx, vec![pidx]));
                        }
                    }
                }
            } else {
                // Cmd/Ctrl+Click on empty automation line adds a point without moving Playhead
                let s = state.x_to_sample(pos.x, rect.left());
                let db = y_to_db(pos.y, rect);
                project.push_undo();
                project.tracks[t_idx].automation.set_point(s, db);
                state.selected_auto_points = None;
                actions.push(TimelineAction::GraphChanged);
            }
        }
    } else if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            // ABSOLUTE PRIORITY: clicking inside an automation point NEVER moves Playhead or Selection!
            if let Some(pidx) = press_auto_point {
                state.pending_play_seek = None;
                project.focused_track = t_idx;
                if mods.alt {
                    project.push_undo();
                    project.tracks[t_idx].automation.remove_point_index(pidx);
                    state.selected_auto_points = None;
                    actions.push(TimelineAction::GraphChanged);
                } else {
                    // Clicking an unselected point selects just it (keeps group if already selected)
                    let already_in_group = state
                        .selected_auto_points
                        .as_ref()
                        .map(|(st, idxs)| *st == t_idx && idxs.contains(&pidx))
                        .unwrap_or(false);
                    if !already_in_group {
                        state.selected_auto_points = Some((t_idx, vec![pidx]));
                    }
                }
                // Plain click on automation point keeps Playhead & Selection untouched!
            } else if press_fade_hit.is_some() || press_trim_hit.is_some() || press_fx_clip.is_some() {
                // Clicking a clip fade, bottom trim, or FX button focuses track without moving Playhead/Selection!
                state.pending_play_seek = None;
                project.focused_track = t_idx;
            } else if mods.alt {
                // Alt (PC) / Option (Mac) + Click on any clip toggles multi-clip selection across tracks for Clip Groups!
                state.selected_auto_points = None;
                if let Some((clip_id, _, _, cs, ce)) = clip_header_rects
                    .iter()
                    .find(|(_, hdr, full, _, _)| hdr.contains(pos) || full.contains(pos))
                {
                    let key = (t_idx, *clip_id);
                    // Seed with previously selected single clip if starting a multi-selection
                    if state.selected_clips.is_empty() {
                        if let Some(prev) = state.selected_clip {
                            if prev != key {
                                state.selected_clips.push(prev);
                            }
                        }
                    }
                    if let Some(gid) = project.clip_group_id(t_idx, *clip_id) {
                        let members = project.clips_in_group(gid);
                        let all_present = members.iter().all(|m| state.selected_clips.contains(m));
                        if all_present {
                            state.selected_clips.retain(|x| !members.contains(x));
                        } else {
                            for m in members {
                                if !state.selected_clips.contains(&m) {
                                    state.selected_clips.push(m);
                                }
                            }
                        }
                    } else if let Some(pidx) = state.selected_clips.iter().position(|&x| x == key) {
                        state.selected_clips.remove(pidx);
                    } else {
                        state.selected_clips.push(key);
                    }
                    state.selected_clip = Some(key);
                    project.focused_track = t_idx;
                    if !project.is_track_selected(t_idx) {
                        project.selected_tracks.push(t_idx);
                    }
                    if state.selected_clips.len() == 1 {
                        project.sel_start = *cs;
                        project.sel_end = *ce;
                    }
                } else {
                    // Alt/Option+Click on empty area selects clip under cursor if any
                    project.select_only_track(t_idx);
                    let s = state.x_to_sample(pos.x, rect.left());
                    if !is_recording {
                        project.playhead = s;
                        project.select_current_clip();
                    }
                }
            } else if let Some((clip_id, _, _, cs, ce)) = clip_header_rects
                .iter()
                .find(|(_, hdr, _, _, _)| hdr.contains(pos))
            {
                state.selected_auto_points = None;
                // If clicking the top clip header bar INSIDE an active sub-selection on this track,
                // immediately slice the clip into Left | Selected | Right so the selection is movable!
                let click_s = state.x_to_sample(pos.x, rect.left());
                let split_res = if is_selected {
                    project.selection_range().and_then(|(sel_s, sel_e)| {
                        if click_s >= sel_s && click_s <= sel_e {
                            project.split_clip_by_selection(t_idx, *clip_id, sel_s, sel_e)
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };

                project.select_only_track(t_idx);
                if let Some((mid_id, ms, me)) = split_res {
                    state.selected_clip = Some((t_idx, mid_id));
                    state.selected_clips.clear();
                    project.sel_start = ms;
                    project.sel_end = me;
                    if !is_recording {
                        project.playhead = ms;
                        actions.push(TimelineAction::Seek(ms));
                    }
                    actions.push(TimelineAction::GraphChanged);
                } else {
                    // Normal clip header click selects that exact clip (and all members if it's in a Clip Group!)
                    state.selected_clip = Some((t_idx, *clip_id));
                    if let Some(gid) = project.clip_group_id(t_idx, *clip_id) {
                        state.selected_clips = project.clips_in_group(gid);
                    } else {
                        state.selected_clips.clear();
                    }
                    project.sel_start = *cs;
                    project.sel_end = *ce;
                    if !is_recording {
                        project.playhead = *cs;
                        actions.push(TimelineAction::Seek(*cs));
                    }
                }
            } else if mods.shift {
                // Shift+Click extends multi-track selection range to this track
                state.selected_auto_points = None;
                project.select_track_range(project.focused_track, t_idx);
            } else {
                // Plain click away from dots focuses track, clears auto-point & multi-clip selection,
                // and moves Playhead (while playing, defers seek briefly so double-clicking to add a
                // volume automation dot NEVER interrupts or jumps the rolling Playhead!)
                state.selected_auto_points = None;
                project.select_only_track(t_idx);
                state.selected_clip = None;
                state.selected_clips.clear();
                if !is_recording {
                    let s = state.x_to_sample(pos.x, rect.left());
                    if is_playing && state.show_automation {
                        state.pending_play_seek = Some((s, ui.input(|i| i.time) + 0.24));
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(25));
                    } else {
                        project.playhead = s;
                        actions.push(TimelineAction::Seek(s));
                    }
                }
            }
        }
    }

    if !handled_auto_mod_press && !state.auto_mod_click_consumed && press_fx_clip.is_none() && resp.drag_started() {
        state.pending_play_seek = None;
        if let Some(pos) = press_origin.or_else(|| resp.interact_pointer_pos()) {
            state.undo_pushed_for_drag = false;

            // ABSOLUTE PRIORITY: dragging from an automation point ALWAYS moves the point (or selected group),
            // EXCEPT when Alt/Ctrl is held (those are instant delete / 0dB reset clicks)!
            if let Some(pidx) = press_auto_point {
                if !mods.alt && !mods.ctrl {
                    project.focused_track = t_idx;
                    let in_multi_group = state
                        .selected_auto_points
                        .as_ref()
                        .map(|(st, idxs)| *st == t_idx && idxs.len() > 1 && idxs.contains(&pidx))
                        .unwrap_or(false);
                    if in_multi_group {
                        let idxs = state.selected_auto_points.as_ref().unwrap().1.clone();
                        state.auto_group_drag_orig = idxs
                            .iter()
                            .filter_map(|&i| {
                                project.tracks[t_idx]
                                    .automation
                                    .points
                                    .get(i)
                                    .map(|ap| (i, ap.sample, ap.db))
                            })
                            .collect();
                        let anchor_s = state.x_to_sample(pos.x, rect.left()) as i64;
                        let anchor_db = y_to_db(pos.y, rect);
                        state.drag_mode = DragMode::MoveAutoPointsGroup {
                            track: t_idx,
                            anchor_sample: anchor_s,
                            anchor_db,
                        };
                    } else {
                        state.selected_auto_points = Some((t_idx, vec![pidx]));
                        state.drag_mode = DragMode::MoveAutoPoint {
                            track: t_idx,
                            point_idx: pidx,
                        };
                    }
                }
            } else if let Some(fh) = press_fade_hit {
                project.focused_track = t_idx;
                state.selected_auto_points = None;
                match fh {
                    FadeHit::InHandle(cid) => {
                        state.drag_mode = DragMode::FadeInLength {
                            track: t_idx,
                            clip_id: cid,
                        };
                    }
                    FadeHit::OutHandle(cid) => {
                        state.drag_mode = DragMode::FadeOutLength {
                            track: t_idx,
                            clip_id: cid,
                        };
                    }
                    FadeHit::InCurve(cid) => {
                        let start_curve = project.tracks[t_idx]
                            .clips
                            .iter()
                            .find(|c| c.id == cid)
                            .map(|c| c.fade_in_curve)
                            .unwrap_or(0.0);
                        state.drag_mode = DragMode::FadeInCurve {
                            track: t_idx,
                            clip_id: cid,
                            start_y: pos.y,
                            start_curve,
                        };
                    }
                    FadeHit::OutCurve(cid) => {
                        let start_curve = project.tracks[t_idx]
                            .clips
                            .iter()
                            .find(|c| c.id == cid)
                            .map(|c| c.fade_out_curve)
                            .unwrap_or(0.0);
                        state.drag_mode = DragMode::FadeOutCurve {
                            track: t_idx,
                            clip_id: cid,
                            start_y: pos.y,
                            start_curve,
                        };
                    }
                }
            } else if let Some(th) = press_trim_hit {
                project.focused_track = t_idx;
                state.selected_auto_points = None;
                match th {
                    TrimHit::Start(cid) => {
                        state.selected_clip = Some((t_idx, cid));
                        state.drag_mode = DragMode::TrimClipStart {
                            track: t_idx,
                            clip_id: cid,
                        };
                    }
                    TrimHit::End(cid) => {
                        state.selected_clip = Some((t_idx, cid));
                        state.drag_mode = DragMode::TrimClipEnd {
                            track: t_idx,
                            clip_id: cid,
                        };
                    }
                }
            } else if mods.command && mods.shift {
                // Cmd+Shift+Drag shifts the entire track horizontally!
                state.selected_auto_points = None;
                project.select_only_track(t_idx);
                let grab_s = state.x_to_sample(pos.x, rect.left()) as i64;
                state.drag_mode = DragMode::MoveWholeTrack {
                    track_idx: t_idx,
                    last_sample: grab_s,
                };
            } else if (mods.command || mods.ctrl) && !mods.shift && state.show_automation {
                // Cmd/Ctrl + Drag draws a marquee box to select multiple automation points!
                project.focused_track = t_idx;
                state.selected_auto_points = None;
                state.drag_mode = DragMode::BoxSelectAuto {
                    track: t_idx,
                    start_pos: pos,
                    cur_pos: pos,
                };
            } else if let Some((clip_id, hdr, _, clip_start, clip_end)) = clip_header_rects
                .iter()
                .find(|(_, hdr, full, _, _)| {
                    hdr.contains(pos) || ((mods.shift || mods.alt) && full.contains(pos))
                })
            {
                let grab_s = state.x_to_sample(pos.x, rect.left()) as i64;
                let clicked_hdr = hdr.contains(pos);

                if mods.alt {
                    // Alt (PC) / Option (Mac) + Drag: duplicate clip (or its Clip Group / multi-selection)
                    // and immediately drag the duplicate(s) wherever the user drops them!
                    let clip_gid = project.clip_group_id(t_idx, *clip_id);
                    let (targets, preserve_group) = if let Some(gid) = clip_gid {
                        (project.clips_in_group(gid), true)
                    } else if state.selected_clips.len() > 1
                        && state.selected_clips.contains(&(t_idx, *clip_id))
                    {
                        (state.selected_clips.clone(), false)
                    } else {
                        (vec![(t_idx, *clip_id)], false)
                    };

                    project.push_undo();
                    state.undo_pushed_for_drag = true;
                    let duped = project.duplicate_clips_in_place_no_undo(&targets, preserve_group);
                    if !duped.is_empty() {
                        let primary_idx = targets
                            .iter()
                            .position(|&x| x == (t_idx, *clip_id))
                            .unwrap_or(0);
                        let primary_new_id = duped[primary_idx].1;
                        state.clip_drag_items = duped
                            .iter()
                            .map(|&(ti, new_id, st)| (new_id, ti, ti, st))
                            .collect();
                        state.selected_clip = Some((t_idx, primary_new_id));
                        if duped.len() > 1 {
                            state.selected_clips =
                                duped.iter().map(|&(ti, new_id, _)| (ti, new_id)).collect();
                        } else {
                            state.selected_clips.clear();
                        }
                        project.select_only_track(t_idx);
                        state.drag_mode = DragMode::MoveClips {
                            origin_track: t_idx,
                            anchor_track: t_idx,
                            anchor_sample: grab_s,
                            primary_clip_id: primary_new_id,
                            sync_selection: false,
                            is_duplicate_drag: true,
                            started_on_header: clicked_hdr,
                        };
                        actions.push(TimelineAction::GraphChanged);
                    }
                } else {
                    // Dragging the top header bar INSIDE an active sub-selection immediately slices
                    // Left | Mid | Right and starts moving ONLY the newly isolated middle clip!
                    let split_res = if clicked_hdr && is_selected {
                        project.selection_range().and_then(|(sel_s, sel_e)| {
                            let gs = grab_s.max(0) as u64;
                            if gs >= sel_s && gs <= sel_e {
                                project.split_clip_by_selection(t_idx, *clip_id, sel_s, sel_e)
                            } else {
                                None
                            }
                        })
                    } else {
                        None
                    };

                    project.select_only_track(t_idx);
                    if let Some((mid_id, ms, me)) = split_res {
                        state.undo_pushed_for_drag = true; // split + move share 1 Undo step
                        state.selected_clip = Some((t_idx, mid_id));
                        state.selected_clips.clear();
                        project.sel_start = ms;
                        project.sel_end = me;
                        state.clip_drag_items = vec![(mid_id, t_idx, t_idx, ms)];
                        state.drag_mode = DragMode::MoveClips {
                            origin_track: t_idx,
                            anchor_track: t_idx,
                            anchor_sample: grab_s,
                            primary_clip_id: mid_id,
                            sync_selection: true,
                            is_duplicate_drag: false,
                            started_on_header: true,
                        };
                        actions.push(TimelineAction::GraphChanged);
                    } else {
                        // Normal clip drag: if clip belongs to a Clip Group (or Alt multi-selection), move ALL together!
                        let clip_gid = project.clip_group_id(t_idx, *clip_id);
                        let targets: Vec<(usize, u64)> = if let Some(gid) = clip_gid {
                            let members = project.clips_in_group(gid);
                            state.selected_clips = members.clone();
                            members
                        } else if state.selected_clips.len() > 1
                            && state.selected_clips.contains(&(t_idx, *clip_id))
                        {
                            state.selected_clips.clone()
                        } else {
                            state.selected_clips.clear();
                            vec![(t_idx, *clip_id)]
                        };

                        state.clip_drag_items = targets
                            .iter()
                            .filter_map(|&(ti, cid)| {
                                project.tracks.get(ti).and_then(|tr| {
                                    tr.clips
                                        .iter()
                                        .find(|c| c.id == cid)
                                        .map(|c| (cid, ti, ti, c.timeline_start))
                                })
                            })
                            .collect();

                        let matches_sel = state.clip_drag_items.len() == 1
                            && project.selection_range() == Some((*clip_start, *clip_end));
                        state.selected_clip = Some((t_idx, *clip_id));
                        state.drag_mode = DragMode::MoveClips {
                            origin_track: t_idx,
                            anchor_track: t_idx,
                            anchor_sample: grab_s,
                            primary_clip_id: *clip_id,
                            sync_selection: matches_sel,
                            is_duplicate_drag: false,
                            started_on_header: clicked_hdr,
                        };
                    }
                }
            } else {
                // Dragging across 1 track selects 1 track; dragging vertically across tracks selects all spanned tracks!
                project.select_only_track(t_idx);
                state.selected_clip = None;
                state.selected_clips.clear();
                let s = state.x_to_sample(pos.x, rect.left());
                project.sel_start = s;
                project.sel_end = s;
                if !is_recording {
                    project.playhead = s;
                    actions.push(TimelineAction::Seek(s));
                }
                state.drag_mode = DragMode::SelectRange {
                    anchor_sample: s,
                    anchor_track: t_idx,
                };
            }
        }
    }

    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            match state.drag_mode {
                DragMode::FadeInLength { track, clip_id } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let cur_s = state.x_to_sample(pos.x, rect.left());
                    if let Some(c) = project.tracks[t_idx].clips.iter_mut().find(|c| c.id == clip_id) {
                        let max_in = c.length.saturating_sub(c.fade_out_samples);
                        let new_in = cur_s.saturating_sub(c.timeline_start).min(max_in);
                        // Snap to exact 0 if dragged within 3px of clip start
                        let snap_zero = (3.0 * state.samples_per_px) as u64;
                        c.fade_in_samples = if new_in <= snap_zero { 0 } else { new_in };
                        c.auto_fade_in = false;
                    }
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::FadeOutLength { track, clip_id } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let cur_s = state.x_to_sample(pos.x, rect.left());
                    if let Some(c) = project.tracks[t_idx].clips.iter_mut().find(|c| c.id == clip_id) {
                        let max_out = c.length.saturating_sub(c.fade_in_samples);
                        let end_s = c.timeline_end();
                        let new_out = end_s.saturating_sub(cur_s).min(max_out);
                        let snap_zero = (3.0 * state.samples_per_px) as u64;
                        c.fade_out_samples = if new_out <= snap_zero { 0 } else { new_out };
                        c.auto_fade_out = false;
                    }
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::FadeInCurve {
                    track,
                    clip_id,
                    start_y,
                    start_curve,
                } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let delta = (start_y - pos.y) / (wave_h * 0.55).max(30.0);
                    let mut new_c = (start_curve + delta).clamp(-1.0, 1.0);
                    if new_c.abs() < 0.04 {
                        new_c = 0.0; // gentle detent at straight linear
                    }
                    if let Some(c) = project.tracks[t_idx].clips.iter_mut().find(|c| c.id == clip_id) {
                        c.fade_in_curve = new_c;
                    }
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::FadeOutCurve {
                    track,
                    clip_id,
                    start_y,
                    start_curve,
                } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let delta = (start_y - pos.y) / (wave_h * 0.55).max(30.0);
                    let mut new_c = (start_curve + delta).clamp(-1.0, 1.0);
                    if new_c.abs() < 0.04 {
                        new_c = 0.0; // gentle detent at straight linear
                    }
                    if let Some(c) = project.tracks[t_idx].clips.iter_mut().find(|c| c.id == clip_id) {
                        c.fade_out_curve = new_c;
                    }
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::TrimClipStart { track, clip_id } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let cur_s = state.x_to_sample(pos.x, rect.left());
                    project.trim_clip_start_no_undo(t_idx, clip_id, cur_s);
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::TrimClipEnd { track, clip_id } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let cur_s = state.x_to_sample(pos.x, rect.left());
                    project.trim_clip_end_no_undo(t_idx, clip_id, cur_s);
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::SelectRange {
                    anchor_sample,
                    anchor_track,
                } => {
                    let cur = state.x_to_sample(pos.x, rect.left());
                    project.sel_start = anchor_sample.min(cur);
                    project.sel_end = anchor_sample.max(cur);

                    // Determine hovered track vertically so dragging across multiple tracks selects all of them!
                    if !track_y_bounds.is_empty() {
                        let mut cur_track = anchor_track;
                        if pos.y <= track_y_bounds[0].0 {
                            cur_track = 0;
                        } else if pos.y >= track_y_bounds[track_y_bounds.len() - 1].1 {
                            cur_track = track_y_bounds.len() - 1;
                        } else {
                            for (i, &(y0, y1)) in track_y_bounds.iter().enumerate() {
                                if pos.y >= y0 && pos.y <= y1 {
                                    cur_track = i;
                                    break;
                                }
                            }
                        }
                        project.select_track_range(anchor_track, cur_track);
                    }
                }
                DragMode::BoxSelectAuto {
                    track,
                    start_pos,
                    ..
                } if track == t_idx => {
                    let box_rect = Rect::from_two_pos(start_pos, pos);
                    state.drag_mode = DragMode::BoxSelectAuto {
                        track: t_idx,
                        start_pos,
                        cur_pos: pos,
                    };
                    let mut hit_idxs: Vec<usize> = Vec::new();
                    for (idx, ap) in project.tracks[t_idx].automation.points.iter().enumerate() {
                        let cx = state.sample_to_x(ap.sample, rect.left());
                        let cy = db_to_y(ap.db, rect);
                        if box_rect.contains(Pos2::new(cx, cy)) {
                            hit_idxs.push(idx);
                        }
                    }
                    if hit_idxs.is_empty() {
                        state.selected_auto_points = None;
                    } else {
                        state.selected_auto_points = Some((t_idx, hit_idxs));
                    }
                }
                DragMode::MoveAutoPointsGroup {
                    track,
                    anchor_sample,
                    anchor_db,
                } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let cur_s = state.x_to_sample(pos.x, rect.left()) as i64;
                    let cur_db = y_to_db(pos.y, rect);
                    let raw_delta_s = cur_s - anchor_sample;
                    let delta_db = cur_db - anchor_db;

                    // Clamp group horizontal movement so no selected point crosses any adjacent unselected point!
                    let pts = &mut project.tracks[t_idx].automation.points;
                    let selected_idxs: Vec<usize> =
                        state.auto_group_drag_orig.iter().map(|&(i, _, _)| i).collect();
                    let mut min_delta_s = i64::MIN / 2;
                    let mut max_delta_s = i64::MAX / 2;
                    for &(orig_idx, orig_s, _) in &state.auto_group_drag_orig {
                        if orig_idx == 0 {
                            min_delta_s = min_delta_s.max(-(orig_s as i64));
                        } else if !selected_idxs.contains(&(orig_idx - 1)) {
                            if let Some(prev) = pts.get(orig_idx - 1) {
                                let bound = prev.sample.saturating_add(1) as i64 - orig_s as i64;
                                min_delta_s = min_delta_s.max(bound);
                            }
                        }
                        if orig_idx + 1 < pts.len() && !selected_idxs.contains(&(orig_idx + 1)) {
                            if let Some(next) = pts.get(orig_idx + 1) {
                                let bound = next.sample.saturating_sub(1) as i64 - orig_s as i64;
                                max_delta_s = max_delta_s.min(bound);
                            }
                        }
                    }
                    let delta_s = if min_delta_s <= max_delta_s {
                        raw_delta_s.clamp(min_delta_s, max_delta_s)
                    } else {
                        0
                    };

                    for &(orig_idx, orig_s, orig_db) in &state.auto_group_drag_orig {
                        if let Some(ap) = pts.get_mut(orig_idx) {
                            ap.sample = (orig_s as i64 + delta_s).max(0) as u64;
                            ap.db = (orig_db + delta_db).clamp(MIN_DB, MAX_DB);
                        }
                    }
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::MoveAutoPoint { track, point_idx } if track == t_idx => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }
                    let pts = &mut project.tracks[t_idx].automation.points;
                    if point_idx < pts.len() {
                        // Clamp horizontally strictly between previous & next automation dots so dots never cross!
                        let min_s = if point_idx > 0 {
                            pts[point_idx - 1].sample.saturating_add(1)
                        } else {
                            0
                        };
                        let max_s = if point_idx + 1 < pts.len() {
                            pts[point_idx + 1].sample.saturating_sub(1)
                        } else {
                            u64::MAX
                        };
                        let raw_s = state.x_to_sample(pos.x, rect.left());
                        let new_s = if min_s <= max_s {
                            raw_s.clamp(min_s, max_s)
                        } else {
                            pts[point_idx].sample
                        };
                        let new_db = y_to_db(pos.y, rect);
                        pts[point_idx].sample = new_s;
                        pts[point_idx].db = new_db;
                        state.selected_auto_points = Some((t_idx, vec![point_idx]));
                    }
                    actions.push(TimelineAction::GraphChanged);
                }
                DragMode::MoveWholeTrack {
                    track_idx,
                    last_sample,
                } if track_idx == t_idx => {
                    let cur = state.x_to_sample(pos.x, rect.left()) as i64;
                    let delta = cur - last_sample;
                    if delta != 0 {
                        if !state.undo_pushed_for_drag {
                            project.push_undo();
                            state.undo_pushed_for_drag = true;
                        }
                        project.shift_whole_track_no_undo(t_idx, delta);
                        state.drag_mode = DragMode::MoveWholeTrack {
                            track_idx: t_idx,
                            last_sample: cur,
                        };
                        actions.push(TimelineAction::GraphChanged);
                    }
                }
                DragMode::MoveClips {
                    origin_track,
                    anchor_track,
                    anchor_sample,
                    primary_clip_id,
                    sync_selection,
                    is_duplicate_drag,
                    started_on_header,
                } if origin_track == t_idx => {
                    if !state.undo_pushed_for_drag {
                        project.push_undo();
                        state.undo_pushed_for_drag = true;
                    }

                    let hover_track = if let Some(first) = track_y_bounds.first() {
                        if pos.y < first.0 {
                            0
                        } else if pos.y >= track_y_bounds.last().unwrap().1 {
                            track_y_bounds.len() - 1
                        } else {
                            track_y_bounds
                                .iter()
                                .position(|&(y0, y1)| pos.y >= y0 && pos.y < y1)
                                .unwrap_or(anchor_track)
                        }
                    } else {
                        anchor_track
                    };

                    // Holding Shift while dragging clips to another track locks the horizontal position
                    // (delta_s = 0) so the clip stays at the exact same timeline timestamp!
                    let shift_vertical_lock =
                        mods.shift && (started_on_header || hover_track != anchor_track);

                    ui.ctx().set_cursor_icon(if is_duplicate_drag {
                        egui::CursorIcon::Copy
                    } else if shift_vertical_lock {
                        egui::CursorIcon::ResizeVertical
                    } else {
                        egui::CursorIcon::Grabbing
                    });

                    let cur_s = state.x_to_sample(pos.x, rect.left()) as i64;
                    let raw_delta_s = if shift_vertical_lock {
                        0
                    } else {
                        cur_s - anchor_sample
                    };
                    let min_orig_start = state
                        .clip_drag_items
                        .iter()
                        .map(|&(_, _, _, st)| st)
                        .min()
                        .unwrap_or(0) as i64;
                    let delta_s = raw_delta_s.max(-min_orig_start);

                    if state.clip_drag_items.len() == 1 {
                        let (cid, _orig_t, cur_t, orig_s) = state.clip_drag_items[0];
                        let new_start = (orig_s as i64 + delta_s).max(0) as u64;
                        let to_track = hover_track;
                        project.move_clip_no_undo(cur_t, cid, to_track, new_start);
                        let active_track =
                            if to_track != cur_t && !project.tracks[cur_t].sync {
                                to_track
                            } else {
                                cur_t
                            };
                        state.clip_drag_items[0].2 = active_track;
                        state.selected_clip = Some((active_track, cid));
                        if sync_selection {
                            if let Some(moved) = project.tracks[active_track]
                                .clips
                                .iter()
                                .find(|c| c.id == cid)
                            {
                                project.sel_start = moved.timeline_start;
                                project.sel_end = moved.timeline_end();
                            }
                        }
                        if active_track != cur_t {
                            project.select_only_track(active_track);
                        }
                    } else if state.clip_drag_items.len() > 1 {
                        let raw_delta_t = hover_track as isize - anchor_track as isize;
                        let min_orig_t = state
                            .clip_drag_items
                            .iter()
                            .map(|&(_, ot, _, _)| ot)
                            .min()
                            .unwrap_or(0) as isize;
                        let max_orig_t = state
                            .clip_drag_items
                            .iter()
                            .map(|&(_, ot, _, _)| ot)
                            .max()
                            .unwrap_or(0) as isize;
                        let max_t = project.tracks.len().saturating_sub(1) as isize;
                        let delta_t = raw_delta_t.clamp(-min_orig_t, max_t - max_orig_t);

                        project.move_clip_group_no_undo(
                            &mut state.clip_drag_items,
                            delta_s,
                            delta_t,
                        );
                        state.selected_clips = state
                            .clip_drag_items
                            .iter()
                            .map(|&(cid, _, ct, _)| (ct, cid))
                            .collect();
                        if let Some(&(_, _, ct, _)) = state
                            .clip_drag_items
                            .iter()
                            .find(|&&(cid, _, _, _)| cid == primary_clip_id)
                        {
                            state.selected_clip = Some((ct, primary_clip_id));
                            project.focused_track = ct;
                        }
                    }
                    actions.push(TimelineAction::GraphChanged);
                }
                _ => {}
            }
        }
    }

    // Right-click Context Menu (lock target clip & timestamp at the exact moment of right-click!)
    // Suppressed when right-clicking the clip `FX` badge (toggles FX ON/OFF) or macOS Ctrl+Click on an automation dot.
    let suppress_ctx = state.suppress_context_menu
        || handled_fx_right_click
        || hovered_fx_clip.is_some()
        || (cfg!(target_os = "macos") && mods.ctrl);
    if resp.secondary_clicked() && !handled_auto_mod_press && !suppress_ctx {
        let click_pos = resp.interact_pointer_pos().or(pointer_pos);
        state.context_menu_track_sample =
            click_pos.map(|pos| state.x_to_sample(pos.x, rect.left()));
        let hit = click_pos.and_then(|pos| {
            clip_header_rects
                .iter()
                .find(|(_, hdr, full, _, _)| hdr.contains(pos) || full.contains(pos))
                .map(|&(id, hdr, _, cs, ce)| (id, cs, ce, hdr.contains(pos)))
        });
        state.context_menu_clip = hit.map(|(id, _, _, _)| (t_idx, id));
        if let Some((cid, cs, ce, hdr_only)) = hit {
            if hdr_only {
                project.sel_start = cs;
                project.sel_end = ce;
                state.selected_clip = Some((t_idx, cid));
            }
        }
    }

    if resp.context_menu_opened() || !suppress_ctx {
    resp.context_menu(|ui| {
        // Preserve multi-track selection if right-clicking inside an already selected track!
        if !project.is_track_selected(t_idx) {
            project.select_only_track(t_idx);
        }

        let mut showed_auto_section = false;
        if let Some((st, ref idxs)) = state.selected_auto_points {
            if st == t_idx && !idxs.is_empty() {
                let n = idxs.len();
                if ui
                    .button(format!(
                        "Copy {} Selected Automation Point(s) ({}C)",
                        n, MOD_PRIMARY
                    ))
                    .clicked()
                {
                    let copied = state.copy_selected_auto_points(project);
                    if copied > 0 {
                        actions.push(TimelineAction::AutoPointsCopied(copied));
                    }
                    ui.close_menu();
                }
                if ui
                    .button(format!(
                        "Delete {} Selected Automation Point(s) ({})",
                        n, KEY_DEL
                    ))
                    .clicked()
                {
                    state.delete_selected_auto_points(project);
                    actions.push(TimelineAction::GraphChanged);
                    ui.close_menu();
                }
                showed_auto_section = true;
            }
        }
        if !state.auto_clipboard.is_empty() {
            let paste_s = state.context_menu_track_sample.unwrap_or(project.playhead);
            let n = state.auto_clipboard.len();
            if ui
                .button(format!(
                    "Paste Automation ({} pts) Here ({})",
                    n,
                    crate::model::format_timecode_full(paste_s, project.sample_rate)
                ))
                .clicked()
            {
                let pasted = state.paste_auto_points(project, t_idx, paste_s);
                if pasted > 0 {
                    actions.push(TimelineAction::AutoPointsPasted {
                        track_idx: t_idx,
                        count: pasted,
                        sample: paste_s,
                    });
                    actions.push(TimelineAction::GraphChanged);
                }
                ui.close_menu();
            }
            showed_auto_section = true;
        }
        if showed_auto_section {
            ui.separator();
        }

        let locked_clip_id = state.context_menu_clip.and_then(|(mt, cid)| {
            if mt == t_idx && project.tracks[t_idx].clips.iter().any(|c| c.id == cid) {
                Some(cid)
            } else {
                None
            }
        });

        if let Some(cid) = locked_clip_id {

            let clip_gid = project.clip_group_id(t_idx, cid);
            let hdr_label = if let Some(gid) = clip_gid {
                let gnum = clip_group_display_number(project, gid);
                let cnt = project.clips_in_group(gid).len();
                format!("Clip Actions  [Group G{} • {} clips]", gnum, cnt)
            } else {
                "Clip Actions".to_string()
            };
            ui.label(
                RichText::new(hdr_label)
                    .size(11.0)
                    .color(
                        clip_gid
                            .map(clip_group_color)
                            .unwrap_or_else(|| Color32::from_rgb(130, 195, 255)),
                    )
                    .strong(),
            );

            // Clip Group controls
            if state.selected_clips.len() >= 2 {
                let first_gid = project
                    .clip_group_id(state.selected_clips[0].0, state.selected_clips[0].1);
                let all_same_group = first_gid.is_some()
                    && state
                        .selected_clips
                        .iter()
                        .all(|&(ti, c)| project.clip_group_id(ti, c) == first_gid);
                if !all_same_group {
                    if ui
                        .button(format!(
                            "Group {} Selected Clips",
                            state.selected_clips.len()
                        ))
                        .clicked()
                    {
                        actions.push(TimelineAction::GroupSelectedClips(
                            state.selected_clips.clone(),
                        ));
                        ui.close_menu();
                    }
                }
            }
            if let Some(gid) = clip_gid {
                let gnum = clip_group_display_number(project, gid);
                let cnt = project.clips_in_group(gid).len();
                if ui.button("Remove from Clip Group").clicked() {
                    actions.push(TimelineAction::RemoveFromClipGroup {
                        track_idx: t_idx,
                        clip_id: cid,
                    });
                    ui.close_menu();
                }
                if ui.button(format!("Ungroup All (G{})", gnum)).clicked() {
                    actions.push(TimelineAction::UngroupClipGroup(gid));
                    ui.close_menu();
                }
                if ui
                    .button(format!("Delete Clip Group ({} clips)", cnt))
                    .clicked()
                {
                    actions.push(TimelineAction::DeleteClipOrGroup {
                        track_idx: t_idx,
                        clip_id: cid,
                    });
                    ui.close_menu();
                }
            } else if state.selected_clips.len() >= 2
                && state.selected_clips.contains(&(t_idx, cid))
            {
                if ui
                    .button(format!(
                        "Delete {} Selected Clips",
                        state.selected_clips.len()
                    ))
                    .clicked()
                {
                    actions.push(TimelineAction::DeleteSelectedClips(
                        state.selected_clips.clone(),
                    ));
                    ui.close_menu();
                }
            } else if ui.button("Delete Clip").clicked() {
                actions.push(TimelineAction::DeleteClipOrGroup {
                    track_idx: t_idx,
                    clip_id: cid,
                });
                ui.close_menu();
            }

            if ui.button("Clip FX (Pan / EQ / CMP / DLY / RVB)...").clicked() {
                actions.push(TimelineAction::OpenClipFx {
                    track_idx: t_idx,
                    clip_id: cid,
                });
                ui.close_menu();
            }
            if ui.button("LEFT MONO Override (L → L+R)").clicked() {
                actions.push(TimelineAction::OverrideClipMono {
                    track_idx: t_idx,
                    clip_id: cid,
                    use_right: false,
                });
                ui.close_menu();
            }
            if ui.button("RIGHT MONO Override (R → L+R)").clicked() {
                actions.push(TimelineAction::OverrideClipMono {
                    track_idx: t_idx,
                    clip_id: cid,
                    use_right: true,
                });
                ui.close_menu();
            }
            if ui.button("Export Reversed to Clip List").clicked() {
                actions.push(TimelineAction::ExportClipReversedToClipList {
                    track_idx: t_idx,
                    clip_id: cid,
                });
                ui.close_menu();
            }
            ui.menu_button("Make Clip Mono From", |ui| {
                for src in [MonoSource::Left, MonoSource::Right, MonoSource::Both] {
                    if ui.button(src.label()).clicked() {
                        actions.push(TimelineAction::MakeClipMono {
                            track_idx: t_idx,
                            clip_id: cid,
                            source: src,
                        });
                        ui.close_menu();
                    }
                }
            });
            let is_clip_muted = project.tracks[t_idx]
                .clips
                .iter()
                .find(|c| c.id == cid)
                .map(|c| c.muted)
                .unwrap_or(false);
            let mute_lbl = if clip_gid.is_some() {
                if is_clip_muted {
                    format!("Unmute Clip Group ({}M)", MOD_PRIMARY)
                } else {
                    format!("Mute Clip Group ({}M)", MOD_PRIMARY)
                }
            } else if is_clip_muted {
                format!("Unmute Clip ({}M)", MOD_PRIMARY)
            } else {
                format!("Mute Clip ({}M)", MOD_PRIMARY)
            };
            if ui.button(mute_lbl).clicked() {
                actions.push(TimelineAction::ToggleMuteClip {
                    track_idx: t_idx,
                    clip_id: cid,
                });
                ui.close_menu();
            }
            if ui
                .button(format!("Duplicate Clip ({}Drag)", MOD_ALT))
                .clicked()
            {
                actions.push(TimelineAction::DuplicateClip {
                    track_idx: t_idx,
                    clip_id: cid,
                });
                ui.close_menu();
            }
            if ui.button("Split Clip at Playhead (S)").clicked() {
                actions.push(TimelineAction::SplitClipAtPlayhead);
                ui.close_menu();
            }
            ui.separator();
        }

        ui.label(
            RichText::new(format!("Track {} — TinyDAW Edit", t_idx + 1))
                .size(11.0)
                .color(Color32::from_rgb(185, 198, 218))
                .strong(),
        );
        if let Some(drop_s) = state.context_menu_track_sample {
            if ui
                .button(format!(
                    "Import Audio File Here ({})...",
                    crate::model::format_timecode_full(drop_s, project.sample_rate)
                ))
                .clicked()
            {
                actions.push(TimelineAction::ImportAudioAt {
                    track_idx: t_idx,
                    sample: drop_s,
                });
                ui.close_menu();
            }
        }
        ui.menu_button("Make Track Mono From", |ui| {
            for src in [MonoSource::Left, MonoSource::Right, MonoSource::Both] {
                if ui.button(src.label()).clicked() {
                    actions.push(TimelineAction::MakeTrackMono {
                        track_idx: t_idx,
                        source: src,
                    });
                    ui.close_menu();
                }
            }
        });
        ui.separator();

        ui.menu_button("Insert Silence at Playhead", |ui| {
            for (idx, (lbl, secs)) in [
                ("0.2 s", 0.2),
                ("0.5 s", 0.5),
                ("1.0 s", 1.0),
                ("5.0 s", 5.0),
                ("10.0 s", 10.0),
            ]
            .iter()
            .enumerate()
            {
                if ui
                    .button(format!("{}  ({}{})", lbl, MOD_PRIMARY, idx + 1))
                    .clicked()
                {
                    actions.push(TimelineAction::InsertSilence(*secs));
                    ui.close_menu();
                }
            }
        });

        ui.separator();

        let has_sel = project.selection_range().is_some();
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new(format!(
                    "Delete Selection / Ripple ({} / {}{})",
                    KEY_DEL, MOD_PRIMARY, KEY_DEL
                )),
            )
            .clicked()
        {
            actions.push(TimelineAction::RippleDelete);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new(format!("Erase Selection / Silence ({}E)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::Erase);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new(format!("Crop Both ({}T)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::CropBoth);
            ui.close_menu();
        }

        ui.separator();
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new(format!("Cut ({}X)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::Cut);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new(format!("Copy ({}C)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::Copy);
            ui.close_menu();
        }
        if ui
            .add_enabled(
                project.clipboard.is_some(),
                egui::Button::new(format!("Paste at Playhead ({}V)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::Paste);
            ui.close_menu();
        }

        ui.separator();
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new(format!("Gain +1 dB (+ / {}↑)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::GainDelta(1.0));
            ui.close_menu();
        }
        if ui
            .add_enabled(
                has_sel,
                egui::Button::new(format!("Gain -1 dB (- / {}↓)", MOD_PRIMARY)),
            )
            .clicked()
        {
            actions.push(TimelineAction::GainDelta(-1.0));
            ui.close_menu();
        }
        if ui.add_enabled(has_sel, egui::Button::new("Fade In (I)")).clicked() {
            actions.push(TimelineAction::FadeIn);
            ui.close_menu();
        }
        if ui.add_enabled(has_sel, egui::Button::new("Fade Out (O)")).clicked() {
            actions.push(TimelineAction::FadeOut);
            ui.close_menu();
        }
        if ui.button("Normalize...").clicked() {
            actions.push(TimelineAction::OpenNormalizeDialog);
            ui.close_menu();
        }

        ui.separator();
        if ui.button("Add Marker at Playhead (M)").clicked() {
            actions.push(TimelineAction::AddMarkerAt(project.playhead));
            ui.close_menu();
        }
        let sel_count = project.active_selected_tracks().len();
        let copy_clip_lbl = if sel_count > 1 {
            format!(
                "Sum Selection ({}) → Clip List (F9 / Shift+{}C)",
                project.selected_tracks_label(),
                MOD_PRIMARY
            )
        } else {
            format!("Copy Selection → Clip List (F9 / Shift+{}C)", MOD_PRIMARY)
        };
        if ui
            .add_enabled(has_sel, egui::Button::new(copy_clip_lbl))
            .clicked()
        {
            actions.push(TimelineAction::CopySelectionToClipList);
            ui.close_menu();
        }
        let inv_clip_lbl = if sel_count > 1 {
            format!(
                "Sum Inverted ({}) → Clip List (Shift+F9 / {}{}C)",
                project.selected_tracks_label(),
                MOD_ALT,
                MOD_PRIMARY
            )
        } else {
            format!(
                "Copy Inverted → Clip List (Shift+F9 / {}{}C)",
                MOD_ALT, MOD_PRIMARY
            )
        };
        if ui
            .add_enabled(has_sel, egui::Button::new(inv_clip_lbl))
            .clicked()
        {
            actions.push(TimelineAction::CopyInvertedToClipList);
            ui.close_menu();
        }
    });
    }
}

fn clip_group_color(gid: u64) -> Color32 {
    const PALETTE: [Color32; 8] = [
        Color32::from_rgb(72, 214, 178),  // Mint
        Color32::from_rgb(245, 180, 62),  // Amber
        Color32::from_rgb(218, 128, 255), // Orchid
        Color32::from_rgb(78, 196, 255),  // Sky
        Color32::from_rgb(255, 118, 130), // Coral
        Color32::from_rgb(162, 224, 78),  // Lime
        Color32::from_rgb(255, 152, 82),  // Tangerine
        Color32::from_rgb(142, 168, 255), // Periwinkle
    ];
    PALETTE[(gid as usize) % PALETTE.len()]
}

fn clip_group_display_number(project: &Project, gid: u64) -> usize {
    let mut ids: Vec<u64> = Vec::new();
    for tr in &project.tracks {
        for c in &tr.clips {
            if let Some(g) = c.group_id {
                if !ids.contains(&g) {
                    ids.push(g);
                }
            }
        }
    }
    ids.sort_unstable();
    ids.iter().position(|&x| x == gid).map(|i| i + 1).unwrap_or(1)
}

fn draw_stereo_out_strip(
    ui: &mut Ui,
    project: &mut Project,
    state: &mut TimelineState,
    rect: Rect,
    actions: &mut Vec<TimelineAction>,
) {
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(2.0), Color32::from_rgb(31, 36, 47));
    p.rect_stroke(
        rect,
        Rounding::same(2.0),
        Stroke::new(1.2_f32, Color32::from_rgb(84, 96, 118)),
    );
    // Warm amber master-bus accent edge on the left
    p.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height())),
        Rounding::ZERO,
        Color32::from_rgb(245, 168, 45),
    );

    let minimized = state.stereo_out_minimized;
    let inner = rect.shrink2(Vec2::new(6.0, if minimized { 2.0 } else { 3.0 }));
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child_ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        // Row 1: Minimize/Maximize toggle + STEREO OUT label + EQ, CMP, LIM (+ dB readout when minimized)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.5;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(if minimized { "▶" } else { "▼" })
                            .font(FontId::monospace(9.0))
                            .color(Color32::from_rgb(230, 236, 246)),
                    )
                    .fill(Color32::from_rgb(42, 49, 62))
                    .min_size(Vec2::new(15.0, 16.0)),
                )
                .on_hover_text(if minimized {
                    "Expand STEREO OUT strip"
                } else {
                    "Minimize STEREO OUT to single row"
                })
                .clicked()
            {
                state.stereo_out_minimized = !state.stereo_out_minimized;
            }
            ui.label(
                RichText::new(if minimized { "ST OUT" } else { "STEREO OUT" })
                    .font(FontId::monospace(if minimized { 8.5 } else { 9.5 }))
                    .color(Color32::from_rgb(248, 205, 110))
                    .strong(),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;

                if minimized {
                    let vol_txt = if project.master.volume_db <= MIN_DB + 0.5 {
                        "-∞".to_string()
                    } else {
                        format!("{:+.1}", project.master.volume_db)
                    };
                    let val_r = ui
                        .add(
                            egui::Label::new(
                                RichText::new(vol_txt)
                                    .font(FontId::monospace(8.5))
                                    .color(Color32::from_rgb(200, 212, 228)),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_text("Master Out dB (double-click to reset to 0.0 dB)");
                    if val_r.double_clicked() {
                        project.master.volume_db = 0.0;
                        actions.push(TimelineAction::GraphChanged);
                    }
                }

                let lim_on = project.master.limiter.is_active();
                let lim_btn = egui::Button::new(
                    RichText::new("LIM")
                        .font(FontId::monospace(8.0))
                        .color(if lim_on {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(170, 180, 195)
                        })
                        .strong(),
                )
                .fill(if lim_on {
                    Color32::from_rgb(215, 48, 48)
                } else {
                    Color32::from_rgb(34, 38, 46)
                })
                .min_size(Vec2::new(24.0, 16.0));
                if ui
                    .add(lim_btn)
                    .on_hover_text("Stereo Out Broadcast Brickwall Limiter (Drive / Ceiling / Release)")
                    .clicked()
                {
                    actions.push(TimelineAction::OpenMasterLimiter);
                }

                let comp_on = project.master.comp.is_active();
                let cmp_btn = egui::Button::new(
                    RichText::new("CMP")
                        .font(FontId::monospace(8.0))
                        .color(if comp_on {
                            Color32::BLACK
                        } else {
                            Color32::from_rgb(170, 180, 195)
                        })
                        .strong(),
                )
                .fill(if comp_on {
                    Color32::from_rgb(240, 165, 42)
                } else {
                    Color32::from_rgb(34, 38, 46)
                })
                .min_size(Vec2::new(24.0, 16.0));
                if ui
                    .add(cmp_btn)
                    .on_hover_text("Stereo Out 1:2.4 One-Knob Compressor")
                    .clicked()
                {
                    actions.push(TimelineAction::OpenMasterComp);
                }

                let eq_on = project.master.eq.is_active();
                let eq_btn = egui::Button::new(
                    RichText::new("EQ")
                        .font(FontId::monospace(8.0))
                        .color(if eq_on {
                            Color32::BLACK
                        } else {
                            Color32::from_rgb(170, 180, 195)
                        })
                        .strong(),
                )
                .fill(if eq_on {
                    Color32::from_rgb(65, 195, 245)
                } else {
                    Color32::from_rgb(34, 38, 46)
                })
                .min_size(Vec2::new(21.0, 16.0));
                if ui
                    .add(eq_btn)
                    .on_hover_text("Stereo Out 4-Band Broadcast EQ (100Hz / 600Hz / 3.5kHz / 15kHz)")
                    .clicked()
                {
                    actions.push(TimelineAction::OpenMasterEq);
                }
            });
        });

        // Row 2 (only when expanded): Master Volume slider (-60 .. +12 dB, double-click resets to 0.0 dB)
        // Styled identically to the high-contrast track VOL bars!
        if !minimized {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let ptr_dbl =
                    ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary));
                let ptr_pos =
                    ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));

                let lbl_resp = ui
                    .add(
                        egui::Label::new(
                            RichText::new("OUT")
                                .font(FontId::monospace(9.0))
                                .color(Color32::from_rgb(205, 222, 242))
                                .strong(),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_text("Double-click to reset Stereo Out volume to 0.0 dB");
                let sl = ui
                    .scope(|ui| {
                        let vis = ui.visuals_mut();
                        vis.widgets.inactive.bg_fill = Color32::from_rgb(9, 13, 19);
                        vis.widgets.inactive.weak_bg_fill = Color32::from_rgb(9, 13, 19);
                        vis.widgets.inactive.bg_stroke =
                            Stroke::new(1.1_f32, Color32::from_rgb(112, 160, 212));
                        vis.widgets.inactive.fg_stroke =
                            Stroke::new(1.6_f32, Color32::from_rgb(235, 246, 255));
                        vis.widgets.hovered.bg_fill = Color32::from_rgb(14, 20, 28);
                        vis.widgets.hovered.bg_stroke =
                            Stroke::new(1.3_f32, Color32::from_rgb(130, 210, 255));
                        vis.widgets.hovered.fg_stroke = Stroke::new(1.8_f32, Color32::WHITE);
                        vis.widgets.active.bg_fill = Color32::from_rgb(16, 24, 34);
                        vis.widgets.active.bg_stroke =
                            Stroke::new(1.4_f32, Color32::from_rgb(250, 215, 95));
                        vis.widgets.active.fg_stroke = Stroke::new(2.0_f32, Color32::WHITE);
                        vis.selection.bg_fill = Color32::from_rgb(46, 152, 232);
                        ui.add(
                            egui::Slider::new(&mut project.master.volume_db, MIN_DB..=MAX_DB)
                                .show_value(false)
                                .trailing_fill(true)
                                .step_by(0.5),
                        )
                        .on_hover_text("Master Volume (double-click to reset to 0.0 dB)")
                    })
                    .inner;
                let vol_txt = if project.master.volume_db <= MIN_DB + 0.5 {
                    "-∞".to_string()
                } else {
                    format!("{:+.1}", project.master.volume_db)
                };
                let val_resp = ui
                    .add(
                        egui::Label::new(
                            RichText::new(vol_txt)
                                .font(FontId::monospace(9.5))
                                .color(Color32::from_rgb(228, 238, 250)),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_text("Double-click to reset Stereo Out volume to 0.0 dB");

                let sl_rect_dbl =
                    ptr_dbl && ptr_pos.map(|p| sl.rect.contains(p)).unwrap_or(false);
                if sl.double_clicked()
                    || sl_rect_dbl
                    || lbl_resp.double_clicked()
                    || val_resp.double_clicked()
                {
                    project.master.volume_db = 0.0;
                    actions.push(TimelineAction::GraphChanged);
                } else if sl.changed() {
                    actions.push(TimelineAction::GraphChanged);
                }
            });
        }
    });
}

fn draw_project_minimap(
    ui: &mut Ui,
    project: &Project,
    state: &mut TimelineState,
    rect: Rect,
    wave_w: f32,
    is_playing_or_rec: bool,
    live_recs: &[LiveRecPreview<'_>],
) {
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, Rounding::same(2.0), Color32::from_rgb(9, 11, 15));
    p.rect_stroke(
        rect,
        Rounding::same(2.0),
        Stroke::new(1.0_f32, Color32::from_rgb(54, 64, 82)),
    );

    let total = project.total_length().max(project.sample_rate as u64 * 10) as f64;
    let map_w = rect.width().max(1.0);
    let samples_per_px = total / map_w as f64;
    let num_tracks = project.tracks.len().max(1);
    let lane_h = rect.height() / num_tracks as f32;

    // Draw miniature per-track waveforms across all tracks (1..6) using precomputed PeakPyramid!
    for (ti, track) in project.tracks.iter().enumerate() {
        let ly0 = rect.top() + ti as f32 * lane_h + 1.0;
        let ly1 = (rect.top() + (ti + 1) as f32 * lane_h - 1.0).max(ly0 + 2.0);
        let mid_y = 0.5 * (ly0 + ly1);
        let half_h = ((ly1 - ly0) * 0.46).max(1.5);

        // Subtle lane divider between tracks
        if ti > 0 {
            p.line_segment(
                [
                    Pos2::new(rect.left(), rect.top() + ti as f32 * lane_h),
                    Pos2::new(rect.right(), rect.top() + ti as f32 * lane_h),
                ],
                Stroke::new(0.75_f32, Color32::from_rgb(28, 34, 45)),
            );
        }

        let is_selected = project.is_track_selected(ti);
        let is_focused = project.focused_track == ti;
        let clip_bg = if is_selected {
            Color32::from_rgba_unmultiplied(255, 255, 255, 14)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 8)
        };
        let wave_col = if track.mute {
            Color32::from_rgb(76, 84, 98)
        } else if is_focused {
            Color32::from_rgb(238, 244, 255)
        } else if is_selected {
            Color32::from_rgb(165, 220, 252)
        } else {
            Color32::from_rgb(142, 156, 178)
        };
        let track_vol = db_to_linear(track.volume_db);

        for c in &track.clips {
            let x0 = (rect.left() + (c.timeline_start as f64 / total) as f32 * map_w)
                .clamp(rect.left(), rect.right());
            let x1 = (rect.left() + (c.timeline_end() as f64 / total) as f32 * map_w)
                .clamp(rect.left(), rect.right());
            if x1 <= x0 {
                continue;
            }

            // Subtle clip presence bed so quiet sections are still visible
            p.rect_filled(
                Rect::from_min_max(Pos2::new(x0, ly0), Pos2::new(x1.max(x0 + 1.0), ly1)),
                Rounding::ZERO,
                clip_bg,
            );

            // Fast O(1) PeakPyramid miniature waveform column per pixel
            let px_start = x0.floor() as i32;
            let px_end = x1.ceil() as i32;
            for px_i in px_start..=px_end {
                let px_f = px_i as f32;
                let rel_x0 = (px_f - rect.left()).max(0.0) as f64;
                let rel_x1 = ((px_f + 1.0 - rect.left()) as f64).max(rel_x0 + 0.5);
                let tl0 = (rel_x0 * samples_per_px) as u64;
                let tl1 = ((rel_x1 * samples_per_px) as u64).max(tl0 + 1);

                let c_tl0 = tl0.max(c.timeline_start);
                let c_tl1 = tl1.min(c.timeline_end());
                if c_tl1 <= c_tl0 {
                    continue;
                }

                let src0 = (c.source_offset + (c_tl0 - c.timeline_start)) as usize;
                let src1 = (c.source_offset + (c_tl1 - c.timeline_start)) as usize;
                let pk = c.source.peaks.query_range(
                    &c.source.left,
                    c.source.right.as_deref(),
                    src0,
                    src1,
                );

                let tl_mid = (c_tl0 + c_tl1) / 2;
                let g = track.automation.gain_at(tl_mid) * track_vol * c.gain_linear;
                let env = pk.max.abs().max(pk.min.abs());
                let amp = (env * g * state.vertical_zoom).clamp(0.0, 1.0);
                let bar_h = (amp * half_h).max(0.5);
                p.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(px_f, mid_y - bar_h),
                        Pos2::new(px_f + 1.0, mid_y + bar_h),
                    ),
                    Rounding::ZERO,
                    wave_col,
                );
            }
        }

        // Live red recording region on minimap so you can always see active recording while browsing the past!
        if let Some(rec) = live_recs.iter().find(|r| r.track_idx == ti) {
            if !rec.samples.is_empty() {
                let proj_len = ((rec.samples.len() as f64) * (project.sample_rate.max(1) as f64)
                    / (rec.input_sr.max(1) as f64))
                    .round() as u64;
                let r_end = rec.start_sample + proj_len;
                let rx0 = (rect.left() + (rec.start_sample as f64 / total) as f32 * map_w)
                    .clamp(rect.left(), rect.right());
                let rx1 = (rect.left() + (r_end as f64 / total) as f32 * map_w)
                    .clamp(rect.left(), rect.right());
                p.rect_filled(
                    Rect::from_min_max(Pos2::new(rx0, ly0), Pos2::new(rx1.max(rx0 + 1.5), ly1)),
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(235, 55, 55, 130),
                );
            }
        }
    }

    // Subtle orange marker ticks on minimap
    for m in &project.markers {
        let mx = rect.left() + (m.sample as f64 / total) as f32 * map_w;
        if mx >= rect.left() && mx <= rect.right() {
            p.line_segment(
                [Pos2::new(mx, rect.top() + 1.0), Pos2::new(mx, rect.bottom() - 1.0)],
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(245, 165, 45, 175)),
            );
        }
    }

    // Selection band on minimap
    if let Some((s, e)) = project.selection_range() {
        let sx = rect.left() + (s as f64 / total) as f32 * map_w;
        let ex = rect.left() + (e as f64 / total) as f32 * map_w;
        p.rect_filled(
            Rect::from_min_max(Pos2::new(sx, rect.top()), Pos2::new(ex.max(sx + 1.0), rect.bottom())),
            Rounding::ZERO,
            Color32::from_rgba_unmultiplied(70, 210, 125, 65),
        );
    }

    // Current Viewport Window Rectangle
    let vx0 = rect.left() + (state.view_start_sample / total) as f32 * map_w;
    let view_span = wave_w as f64 * state.samples_per_px;
    let vx1 = rect.left() + ((state.view_start_sample + view_span) / total) as f32 * map_w;
    let vp_rect = Rect::from_min_max(
        Pos2::new(vx0.clamp(rect.left(), rect.right()), rect.top() + 1.0),
        Pos2::new(vx1.clamp(rect.left(), rect.right()), rect.bottom() - 1.0),
    );
    p.rect_filled(
        vp_rect,
        Rounding::ZERO,
        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
    );
    p.rect_stroke(
        vp_rect,
        Rounding::ZERO,
        Stroke::new(1.5_f32, Color32::from_rgb(200, 215, 235)),
    );

    // Playhead tick on minimap
    let ph_x = rect.left() + (project.playhead as f64 / total) as f32 * map_w;
    p.line_segment(
        [Pos2::new(ph_x, rect.top()), Pos2::new(ph_x, rect.bottom())],
        Stroke::new(1.5_f32, Color32::WHITE),
    );

    // Click/drag on minimap to pan view instantaneously (auto-pauses Follow Playhead!)
    let resp = ui.interact(rect, ui.id().with("project_minimap"), Sense::click_and_drag());
    if resp.clicked() || resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            state.drag_mode = DragMode::PanMinimap;
            if is_playing_or_rec && state.follow_playhead {
                state.follow_playhead = false;
            }
            let frac = ((pos.x - rect.left()) / map_w).clamp(0.0, 1.0) as f64;
            let center_s = frac * total;
            state.view_start_sample = (center_s - view_span * 0.5).max(0.0);
        }
    }
}

fn draw_dashed_vline(painter: &egui::Painter, x: f32, y0: f32, y1: f32, stroke: Stroke) {
    let mut y = y0;
    while y < y1 {
        let ny = (y + 5.0).min(y1);
        painter.line_segment([Pos2::new(x, y), Pos2::new(x, ny)], stroke);
        y += 9.0;
    }
}

// Keep Arc import utilized cleanly
#[allow(dead_code)]
fn _keep_arc(_: Option<Arc<AudioBuffer>>) {}

/// Query live `(ctrl_down, alt_down)` directly from the OS on macOS as a zero-lag supplement to winit modifiers.
#[cfg(target_os = "macos")]
fn live_os_ctrl_alt() -> (bool, bool) {
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    unsafe {
        let msg_u64: unsafe extern "C" fn(*mut c_void, *mut c_void) -> u64 =
            std::mem::transmute(objc_msgSend as *const ());
        let cls = objc_getClass(b"NSEvent\0".as_ptr() as *const c_char);
        if cls.is_null() {
            return (false, false);
        }
        let flags = msg_u64(
            cls,
            sel_registerName(b"modifierFlags\0".as_ptr() as *const c_char),
        );
        // NSEventModifierFlagControl = 1 << 18, NSEventModifierFlagOption = 1 << 19
        ((flags & (1 << 18)) != 0, (flags & (1 << 19)) != 0)
    }
}

#[cfg(not(target_os = "macos"))]
fn live_os_ctrl_alt() -> (bool, bool) {
    (false, false)
}

/// Query real-time pointer position inside TinyDAW's egui viewport during OS Finder/Explorer file drags
/// (winit 0.30 does NOT emit CursorMoved events during NSDraggingSession or Win32 IDropTarget drags!).
#[cfg(target_os = "macos")]
fn live_os_drag_pointer_pos(ctx: &egui::Context) -> Option<Pos2> {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    unsafe {
        let msg_ptr: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_usize: unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_ptr_usize: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_bool: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i8 =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_point: unsafe extern "C" fn(*mut c_void, *mut c_void) -> NSPoint =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_point_from_pt: unsafe extern "C" fn(*mut c_void, *mut c_void, NSPoint) -> NSPoint =
            std::mem::transmute(objc_msgSend as *const ());
        let msg_point_from_pt_view: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            NSPoint,
            *mut c_void,
        ) -> NSPoint = std::mem::transmute(objc_msgSend as *const ());

        let ns_event_cls = objc_getClass(b"NSEvent\0".as_ptr() as *const c_char);
        let ns_app_cls = objc_getClass(b"NSApplication\0".as_ptr() as *const c_char);
        if ns_event_cls.is_null() || ns_app_cls.is_null() {
            return None;
        }
        let mouse_screen = msg_point(
            ns_event_cls,
            sel_registerName(b"mouseLocation\0".as_ptr() as *const c_char),
        );
        let app = msg_ptr(
            ns_app_cls,
            sel_registerName(b"sharedApplication\0".as_ptr() as *const c_char),
        );
        if app.is_null() {
            return None;
        }
        let mut win = msg_ptr(
            app,
            sel_registerName(b"keyWindow\0".as_ptr() as *const c_char),
        );
        if win.is_null() {
            win = msg_ptr(
                app,
                sel_registerName(b"mainWindow\0".as_ptr() as *const c_char),
            );
        }
        if win.is_null() {
            let wins = msg_ptr(
                app,
                sel_registerName(b"windows\0".as_ptr() as *const c_char),
            );
            if !wins.is_null() {
                let count = msg_usize(wins, sel_registerName(b"count\0".as_ptr() as *const c_char));
                let sel_at = sel_registerName(b"objectAtIndex:\0".as_ptr() as *const c_char);
                let sel_vis = sel_registerName(b"isVisible\0".as_ptr() as *const c_char);
                let sel_can_main =
                    sel_registerName(b"canBecomeMainWindow\0".as_ptr() as *const c_char);
                for idx in 0..count {
                    let w = msg_ptr_usize(wins, sel_at, idx);
                    if !w.is_null() && msg_bool(w, sel_vis) != 0 && msg_bool(w, sel_can_main) != 0 {
                        win = w;
                        break;
                    }
                }
                if win.is_null() {
                    for idx in 0..count {
                        let w = msg_ptr_usize(wins, sel_at, idx);
                        if !w.is_null() && msg_bool(w, sel_vis) != 0 {
                            win = w;
                            break;
                        }
                    }
                }
            }
        }
        if win.is_null() {
            return None;
        }
        let win_pt = msg_point_from_pt(
            win,
            sel_registerName(b"convertPointFromScreen:\0".as_ptr() as *const c_char),
            mouse_screen,
        );
        let view = msg_ptr(
            win,
            sel_registerName(b"contentView\0".as_ptr() as *const c_char),
        );
        if view.is_null() {
            return None;
        }
        let view_pt = msg_point_from_pt_view(
            view,
            sel_registerName(b"convertPoint:fromView:\0".as_ptr() as *const c_char),
            win_pt,
            std::ptr::null_mut(),
        );
        let is_flipped = msg_bool(
            view,
            sel_registerName(b"isFlipped\0".as_ptr() as *const c_char),
        ) != 0;
        let z = ctx.zoom_factor().max(0.01) as f64;
        let y_pts = if is_flipped {
            view_pt.y
        } else {
            (ctx.screen_rect().height() as f64 * z) - view_pt.y
        };
        Some(Pos2::new((view_pt.x / z) as f32, (y_pts / z) as f32))
    }
}

#[cfg(target_os = "windows")]
fn live_os_drag_pointer_pos(ctx: &egui::Context) -> Option<Pos2> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct POINT {
        x: i32,
        y: i32,
    }
    const GA_ROOT: u32 = 2;
    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(lp_point: *mut POINT) -> i32;
        fn WindowFromPoint(point: POINT) -> *mut std::ffi::c_void;
        fn GetAncestor(hwnd: *mut std::ffi::c_void, ga_flags: u32) -> *mut std::ffi::c_void;
        fn GetWindowThreadProcessId(hwnd: *mut std::ffi::c_void, lpdw_process_id: *mut u32) -> u32;
        fn ScreenToClient(hwnd: *mut std::ffi::c_void, lp_point: *mut POINT) -> i32;
    }
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return None;
        }
        let raw_hwnd = WindowFromPoint(pt);
        if raw_hwnd.is_null() {
            return None;
        }
        let hwnd = {
            let root = GetAncestor(raw_hwnd, GA_ROOT);
            if root.is_null() {
                raw_hwnd
            } else {
                root
            }
        };
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() {
            return None;
        }
        if ScreenToClient(hwnd, &mut pt) == 0 {
            return None;
        }
        let ppp = ctx.pixels_per_point().max(0.01);
        Some(Pos2::new(pt.x as f32 / ppp, pt.y as f32 / ppp))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn live_os_drag_pointer_pos(_ctx: &egui::Context) -> Option<Pos2> {
    None
}

#[cfg(test)]
mod follow_tests {
    use super::*;

    #[test]
    fn test_logic_style_follow_playhead_recording_and_snap() {
        let mut st = TimelineState::default();
        st.samples_per_px = 100.0; // 1000px viewport => 100_000 samples span
        st.view_start_sample = 0.0;

        // Playhead inside first 80% during recording -> viewport stays calm at 0
        st.follow_playhead_live(50_000, 1000.0, true);
        assert_eq!(st.view_start_sample, 0.0);

        // Playhead passes 80% (e.g. 90_000) -> smoothly rolls keeping playhead anchored at 80% (800px)
        st.follow_playhead_live(90_000, 1000.0, true);
        assert!((st.view_start_sample - 10_000.0).abs() < 1e-6);

        // User pans far back into the past (view_start = 0) while playhead is at 250_000,
        // then re-engages Follow Playhead via ` -> snaps playhead to 80% (view_start = 170_000)
        st.view_start_sample = 0.0;
        st.snap_follow_to_playhead(250_000, 1000.0, true);
        assert!((st.view_start_sample - 170_000.0).abs() < 1e-6);

        // During playback, looping back before view_start snaps cleanly with 15% left margin
        st.follow_playhead_live(20_000, 1000.0, false);
        assert!((st.view_start_sample - 5_000.0).abs() < 1e-6);
    }

    #[test]
    fn test_default_zoom_1x_and_snap_near_track_start() {
        let st = TimelineState::default();
        assert!((st.vertical_zoom - 1.0).abs() < 1e-6);

        let sr = 48_000_u32;
        assert_eq!(snap_near_track_start(0, sr), 0);
        assert_eq!(snap_near_track_start(4_800, sr), 0); // 0.1 s -> snaps to 0
        assert_eq!(snap_near_track_start(9_600, sr), 0); // 0.2 s -> snaps to 0
        assert_eq!(snap_near_track_start(9_601, sr), 9_601); // > 0.2 s -> exact position
    }

    #[test]
    fn test_copy_and_paste_automation_points_relative_offsets_and_undo() {
        let mut proj = Project::new(48_000);
        proj.tracks[0].automation.set_point(10_000, 0.0);
        proj.tracks[0].automation.set_point(20_000, -12.0);
        proj.tracks[0].automation.set_point(30_000, -12.0);
        proj.tracks[0].automation.set_point(40_000, 0.0);

        let mut st = TimelineState::default();
        st.selected_auto_points = Some((0, vec![0, 1, 2, 3]));
        assert_eq!(st.copy_selected_auto_points(&proj), 4);
        assert_eq!(
            st.auto_clipboard,
            vec![(0, 0.0), (10_000, -12.0), (20_000, -12.0), (30_000, 0.0)]
        );

        // Paste onto Track 2 at sample 100_000
        assert_eq!(st.paste_auto_points(&mut proj, 1, 100_000), 4);
        assert_eq!(proj.tracks[1].automation.points.len(), 4);
        assert_eq!(proj.tracks[1].automation.points[0].sample, 100_000);
        assert!((proj.tracks[1].automation.db_at(115_000) - (-12.0)).abs() < 1e-4);

        // Double-click along a sloped ramp returns exact existing dB without shifting the line
        assert!((proj.tracks[1].automation.db_at(105_000) - (-6.0)).abs() < 1e-4);

        // Single Undo removes the entire pasted automation group
        assert!(proj.undo());
        assert!(proj.tracks[1].automation.points.is_empty());
    }
}
