use crate::dsp::{
    MasterBusDsp, MasterBusSettings, MasterLimiterSettings, TrackChannelDsp, TrackCompSettings,
    TrackDelaySettings, TrackEqSettings, TrackReverbSettings, TrackSoftLimiterDsp,
    TrackSoftLimiterSettings,
};
use crate::media;
use crate::model::{
    db_to_linear, pan_gains, AudioBuffer, AutomationCurve, ClipFxSettings, ClipListItem, Marker,
    RecordMode, Track, TrackClip, DEFAULT_TRACKS, MAX_TRACKS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonoSource {
    Left,
    Right,
    Both,
}

impl MonoSource {
    pub fn label(self) -> &'static str {
        match self {
            MonoSource::Left => "Left Channel",
            MonoSource::Right => "Right Channel",
            MonoSource::Both => "Both Channels (Mix)",
        }
    }
}
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

pub const MAX_UNDO_HISTORY: usize = 100;

/// Snapshot used for 100-level Undo/Redo.
#[derive(Clone)]
pub struct ProjectSnapshot {
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub playhead: u64,
    pub sel_start: u64,
    pub sel_end: u64,
    pub focused_track: usize,
    pub selected_tracks: Vec<usize>,
    pub master: MasterBusSettings,
}

/// Complete QEP session state (default 2 tracks, dynamic up to 6 tracks).
pub struct Project {
    pub name: String,
    pub project_dir: Option<PathBuf>,
    pub project_file: Option<PathBuf>,
    pub sample_rate: u32,
    pub tracks: Vec<Track>,
    pub focused_track: usize,
    /// Multi-track selection (always contains at least 1 valid track index).
    pub selected_tracks: Vec<usize>,
    /// Fixed Stereo Out (Master Bus) processing: Volume + 3-Band EQ + 1:2.4 Comp + Broadcast Limiter.
    pub master: MasterBusSettings,
    pub markers: Vec<Marker>,
    pub clip_list: Vec<ClipListItem>,
    pub selected_clip_list_id: Option<u64>,

    // Three QEP cursors (in session samples)
    pub playhead: u64,
    pub sel_start: u64,
    pub sel_end: u64,

    // Broadcast settings
    pub audition_secs: f32,
    pub micro_crossfade_ms: f32,
    /// When true, overlapping clips on the same track automatically crossfade across the exact overlap length.
    pub auto_overlap_xfade: bool,
    pub loop_enabled: bool,
    pub snap_enabled: bool,
    pub record_mode: RecordMode,
    pub master_mute: bool,
    pub normalize_target_db: f32,

    // Clipboard: one or more (relative_track_offset, audio buffer, automation slice)
    pub clipboard: Option<Vec<(usize, Arc<AudioBuffer>, AutomationCurve)>>,

    // Undo / Redo (up to 100 operations as in QEP)
    undo_stack: Vec<ProjectSnapshot>,
    redo_stack: Vec<ProjectSnapshot>,
    pub modified: bool,

    // Monotonic ID generator
    next_id: u64,
}

impl Project {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            name: "Untitled".to_string(),
            project_dir: None,
            project_file: None,
            sample_rate,
            tracks: (0..DEFAULT_TRACKS).map(Track::new).collect(),
            focused_track: 0,
            selected_tracks: vec![0],
            master: MasterBusSettings::default(),
            markers: Vec::new(),
            clip_list: Vec::new(),
            selected_clip_list_id: None,
            playhead: 0,
            sel_start: 0,
            sel_end: 0,
            audition_secs: 2.0,
            micro_crossfade_ms: 8.0,
            auto_overlap_xfade: true,
            loop_enabled: false,
            snap_enabled: false,
            record_mode: RecordMode::Overwrite,
            master_mute: false,
            normalize_target_db: -3.0,
            clipboard: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            modified: false,
            next_id: 1,
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn alloc_id_public(&mut self) -> u64 {
        self.alloc_id()
    }

    /// Restore an existing Clip List into a newly created project, advancing `next_id` so IDs never collide.
    pub fn restore_clip_list(&mut self, clips: Vec<ClipListItem>, selected_id: Option<u64>) {
        let mut max_id = self.next_id;
        for c in &clips {
            max_id = max_id.max(c.id + 1).max(c.buffer.id + 1);
        }
        self.next_id = max_id;
        self.clip_list = clips;
        self.selected_clip_list_id = selected_id.filter(|id| self.clip_list.iter().any(|c| c.id == *id));
    }

    pub fn micro_crossfade_samples(&self) -> u64 {
        ((self.micro_crossfade_ms as f64 / 1000.0) * self.sample_rate as f64).round() as u64
    }

    pub fn audition_samples(&self) -> u64 {
        (self.audition_secs as f64 * self.sample_rate as f64).round() as u64
    }

    /// Ordered `(start, end)` of current selection.
    pub fn selection_range(&self) -> Option<(u64, u64)> {
        let s = self.sel_start.min(self.sel_end);
        let e = self.sel_start.max(self.sel_end);
        if e > s {
            Some((s, e))
        } else {
            None
        }
    }

    pub fn total_length(&self) -> u64 {
        let track_end = self
            .tracks
            .iter()
            .map(|t| t.end_sample())
            .max()
            .unwrap_or(0);
        let marker_end = self
            .markers
            .iter()
            .map(|m| m.sample)
            .max()
            .unwrap_or(0);
        track_end
            .max(marker_end)
            .max(self.playhead)
            .max(self.sel_end)
            .max(self.sample_rate as u64 * 10)
    }

    pub fn content_end(&self) -> u64 {
        self.tracks
            .iter()
            .map(|t| t.end_sample())
            .max()
            .unwrap_or(0)
    }

    pub fn push_undo(&mut self) {
        let snap = ProjectSnapshot {
            tracks: self.tracks.clone(),
            markers: self.markers.clone(),
            playhead: self.playhead,
            sel_start: self.sel_start,
            sel_end: self.sel_end,
            focused_track: self.focused_track,
            selected_tracks: self.selected_tracks.clone(),
            master: self.master,
        };
        self.undo_stack.push(snap);
        if self.undo_stack.len() > MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.modified = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            let cur = ProjectSnapshot {
                tracks: self.tracks.clone(),
                markers: self.markers.clone(),
                playhead: self.playhead,
                sel_start: self.sel_start,
                sel_end: self.sel_end,
                focused_track: self.focused_track,
                selected_tracks: self.selected_tracks.clone(),
                master: self.master,
            };
            self.redo_stack.push(cur);
            self.tracks = prev.tracks;
            self.markers = prev.markers;
            self.playhead = prev.playhead;
            self.sel_start = prev.sel_start;
            self.sel_end = prev.sel_end;
            self.focused_track = prev.focused_track;
            self.selected_tracks = prev.selected_tracks;
            self.master = prev.master;
            self.sanitize_selected_tracks();
            self.modified = true;
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            let cur = ProjectSnapshot {
                tracks: self.tracks.clone(),
                markers: self.markers.clone(),
                playhead: self.playhead,
                sel_start: self.sel_start,
                sel_end: self.sel_end,
                focused_track: self.focused_track,
                selected_tracks: self.selected_tracks.clone(),
                master: self.master,
            };
            self.undo_stack.push(cur);
            self.tracks = next.tracks;
            self.markers = next.markers;
            self.playhead = next.playhead;
            self.sel_start = next.sel_start;
            self.sel_end = next.sel_end;
            self.focused_track = next.focused_track;
            self.selected_tracks = next.selected_tracks;
            self.master = next.master;
            self.sanitize_selected_tracks();
            self.modified = true;
            true
        } else {
            false
        }
    }

    // -------------------------------------------------------------------------
    // Multi-Track Selection Helpers
    // -------------------------------------------------------------------------

    fn sanitize_selected_tracks(&mut self) {
        let len = self.tracks.len();
        if len == 0 {
            self.selected_tracks.clear();
            return;
        }
        if self.focused_track >= len {
            self.focused_track = len - 1;
        }
        self.selected_tracks.retain(|&i| i < len);
        self.selected_tracks.sort_unstable();
        self.selected_tracks.dedup();
        if self.selected_tracks.is_empty() {
            self.selected_tracks.push(self.focused_track);
        }
    }

    /// Always returns a sorted, deduplicated non-empty list of valid selected track indices.
    pub fn active_selected_tracks(&self) -> Vec<usize> {
        let len = self.tracks.len();
        let mut v: Vec<usize> = self
            .selected_tracks
            .iter()
            .copied()
            .filter(|&i| i < len)
            .collect();
        v.sort_unstable();
        v.dedup();
        if v.is_empty() && len > 0 {
            v.push(self.focused_track.min(len - 1));
        }
        v
    }

    pub fn is_track_selected(&self, track_idx: usize) -> bool {
        if self.selected_tracks.is_empty() {
            self.focused_track == track_idx
        } else {
            self.selected_tracks.contains(&track_idx)
        }
    }

    pub fn select_only_track(&mut self, track_idx: usize) {
        if track_idx < self.tracks.len() {
            self.focused_track = track_idx;
            self.selected_tracks.clear();
            self.selected_tracks.push(track_idx);
        }
    }

    pub fn toggle_track_selected(&mut self, track_idx: usize) {
        if track_idx >= self.tracks.len() {
            return;
        }
        if let Some(pos) = self.selected_tracks.iter().position(|&i| i == track_idx) {
            if self.selected_tracks.len() > 1 {
                self.selected_tracks.remove(pos);
                if self.focused_track == track_idx {
                    self.focused_track = self.selected_tracks[0];
                }
            }
        } else {
            self.selected_tracks.push(track_idx);
            self.selected_tracks.sort_unstable();
            self.selected_tracks.dedup();
            self.focused_track = track_idx;
        }
    }

    pub fn select_track_range(&mut self, anchor: usize, current: usize) {
        let len = self.tracks.len();
        if len == 0 {
            return;
        }
        let a = anchor.min(len - 1);
        let b = current.min(len - 1);
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        self.selected_tracks = (lo..=hi).collect();
        self.focused_track = b;
    }

    pub fn select_all_tracks(&mut self) {
        self.selected_tracks = (0..self.tracks.len()).collect();
    }

    pub fn selected_tracks_label(&self) -> String {
        self.active_selected_tracks()
            .into_iter()
            .map(|i| format!("T{}", i + 1))
            .collect::<Vec<_>>()
            .join("+")
    }

    // -------------------------------------------------------------------------
    // Clip List & Audio Insertion
    // -------------------------------------------------------------------------

    pub fn add_to_clip_list(
        &mut self,
        buffer: Arc<AudioBuffer>,
        name: Option<String>,
        source_path: Option<PathBuf>,
    ) -> u64 {
        let id = self.alloc_id();
        let item_name = name.unwrap_or_else(|| buffer.name.clone());
        self.clip_list.push(ClipListItem {
            id,
            name: item_name,
            buffer,
            source_path,
        });
        self.selected_clip_list_id = Some(id);
        self.modified = true;
        id
    }

    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    pub fn add_track(&mut self) -> bool {
        if self.tracks.len() >= MAX_TRACKS {
            return false;
        }
        self.push_undo();
        let idx = self.tracks.len();
        self.tracks.push(Track::new(idx));
        self.select_only_track(idx);
        true
    }

    pub fn remove_track(&mut self, idx: usize) -> bool {
        if self.tracks.len() <= 1 || idx >= self.tracks.len() {
            return false;
        }
        self.push_undo();
        self.tracks.remove(idx);
        for (i, t) in self.tracks.iter_mut().enumerate() {
            t.index = i;
        }
        if self.focused_track >= self.tracks.len() {
            self.focused_track = self.tracks.len() - 1;
        }
        // Remap selected track indices after removal
        self.selected_tracks = self
            .selected_tracks
            .iter()
            .filter_map(|&t| {
                if t == idx {
                    None
                } else if t > idx {
                    Some(t - 1)
                } else {
                    Some(t)
                }
            })
            .collect();
        self.sanitize_selected_tracks();
        true
    }

    /// Remove ALL currently selected tracks in a single Undo step (always preserves at least 1 track).
    /// Returns the number of tracks removed.
    pub fn remove_selected_tracks(&mut self) -> usize {
        if self.tracks.len() <= 1 {
            return 0;
        }
        let mut to_remove = self.active_selected_tracks();
        // Always keep at least 1 track (if all tracks are selected, keep the lowest selected track)
        if to_remove.len() >= self.tracks.len() {
            to_remove.remove(0);
        }
        if to_remove.is_empty() {
            return 0;
        }
        self.push_undo();
        let removed_count = to_remove.len();
        for &idx in to_remove.iter().rev() {
            if idx < self.tracks.len() && self.tracks.len() > 1 {
                self.tracks.remove(idx);
            }
        }
        for (i, t) in self.tracks.iter_mut().enumerate() {
            t.index = i;
        }
        if self.focused_track >= self.tracks.len() {
            self.focused_track = self.tracks.len() - 1;
        }
        self.selected_tracks = vec![self.focused_track];
        removed_count
    }

    pub fn insert_buffer_on_track(
        &mut self,
        track_idx: usize,
        pos: u64,
        buffer: Arc<AudioBuffer>,
        name: String,
    ) {
        if track_idx >= self.tracks.len() || buffer.is_empty() {
            return;
        }
        self.push_undo();
        self.insert_buffer_on_track_raw(track_idx, pos, buffer, name, true);
    }

    fn insert_buffer_on_track_raw(
        &mut self,
        track_idx: usize,
        pos: u64,
        buffer: Arc<AudioBuffer>,
        name: String,
        sync_other_tracks: bool,
    ) {
        if track_idx >= self.tracks.len() || buffer.is_empty() {
            return;
        }

        let len = buffer.len();
        let mut insert_pos = pos;

        // QEP Snap rule: don't split an existing clip; snap before or after its midpoint
        if self.snap_enabled {
            for c in &self.tracks[track_idx].clips {
                if insert_pos > c.timeline_start && insert_pos < c.timeline_end() {
                    let mid = c.timeline_start + c.length / 2;
                    insert_pos = if insert_pos < mid {
                        c.timeline_start
                    } else {
                        c.timeline_end()
                    };
                    break;
                }
            }
        }

        let is_synced = self.tracks[track_idx].sync;
        let num_tracks = self.tracks.len();

        // If Sync is ON or Snap is OFF and we're inserting into existing material, split & shift right
        if is_synced {
            self.split_and_shift_track_right(track_idx, insert_pos, len);
            if sync_other_tracks {
                for t in 0..num_tracks {
                    if t != track_idx && self.tracks[t].sync {
                        self.shift_synced_clips_right(t, insert_pos, len);
                    }
                }
            }
        } else {
            // Standard non-sync insert: check if overlapping a clip -> overwrite or split
            if self.snap_enabled {
                // Shift clips at/after insert_pos if needed so nothing is overwritten
                let has_overlap = self.tracks[track_idx]
                    .clips
                    .iter()
                    .any(|c| c.timeline_start < insert_pos + len && c.timeline_end() > insert_pos);
                if has_overlap {
                    self.split_and_shift_track_right(track_idx, insert_pos, len);
                }
            } else {
                // Clear exact region so clip sits cleanly without double-summing
                self.clear_range_on_track_raw(track_idx, insert_pos, insert_pos + len);
            }
        }

        let clip_id = self.alloc_id();
        self.tracks[track_idx].clips.push(TrackClip {
            id: clip_id,
            name,
            source: buffer,
            timeline_start: insert_pos,
            source_offset: 0,
            length: len,
            gain_linear: 1.0,
            fade_in_samples: 0,
            fade_out_samples: 0,
            fade_in_curve: 0.0,
            fade_out_curve: 0.0,
            auto_fade_in: false,
            auto_fade_out: false,
            group_id: None,
            muted: false,
            fx: ClipFxSettings::default(),
        });
        self.tracks[track_idx].sort_clips();
        self.apply_overlap_crossfades_on_track(track_idx);
    }

    fn split_and_shift_track_right(&mut self, track_idx: usize, pos: u64, delta: u64) {
        let mut new_clips = Vec::new();
        let existing = std::mem::take(&mut self.tracks[track_idx].clips);
        for c in existing {
            if c.timeline_end() <= pos {
                new_clips.push(c);
            } else if c.timeline_start >= pos {
                let mut moved = c;
                moved.timeline_start += delta;
                new_clips.push(moved);
            } else {
                // Split clip at `pos`
                let left_len = pos - c.timeline_start;
                let right_len = c.length - left_len;
                let mut left_c = c.clone();
                left_c.length = left_len;
                left_c.fade_out_samples = 0;

                let mut right_c = c;
                right_c.id = self.alloc_id();
                right_c.timeline_start = pos + delta;
                right_c.source_offset += left_len;
                right_c.length = right_len;
                right_c.fade_in_samples = 0;

                new_clips.push(left_c);
                new_clips.push(right_c);
            }
        }
        self.tracks[track_idx].clips = new_clips;
        self.tracks[track_idx].sort_clips();
        self.tracks[track_idx].automation.insert_gap(pos, delta);
    }

    /// QEP Sync Rule #2: Only whole clips starting at or after `pos` move on other synced tracks.
    fn shift_synced_clips_right(&mut self, track_idx: usize, pos: u64, delta: u64) {
        for c in &mut self.tracks[track_idx].clips {
            if c.timeline_start >= pos {
                c.timeline_start += delta;
            }
        }
        self.tracks[track_idx].automation.insert_gap(pos, delta);
    }

    // -------------------------------------------------------------------------
    // Core QEP Editing Operations
    // -------------------------------------------------------------------------

    /// **Ripple Delete (`Ctrl+Del` / `Backspace`)**:
    /// Deletes `[start, end)` on ALL selected tracks, pulls everything right leftward,
    /// AND applies an automatic micro-crossfade at the splice point!
    /// Also shifts any other non-selected synced tracks if any target track has Sync ON.
    pub fn ripple_delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        self.push_undo();
        let targets = self.active_selected_tracks();
        let delta = end - start;
        let xfade = self.micro_crossfade_samples();

        for &ti in &targets {
            self.ripple_delete_on_track_raw(ti, start, end, xfade);
        }

        // Sync other non-selected synced tracks if any target track has Sync ON
        let any_target_synced = targets.iter().any(|&ti| self.tracks[ti].sync);
        if any_target_synced {
            let num_tracks = self.tracks.len();
            for other in 0..num_tracks {
                if !targets.contains(&other) && self.tracks[other].sync {
                    for c in &mut self.tracks[other].clips {
                        if c.timeline_start >= start {
                            c.timeline_start = c.timeline_start.saturating_sub(delta);
                        }
                    }
                    self.tracks[other].automation.ripple_delete(start, end);
                }
            }
        }

        // Shift markers after selection if desired? Keep markers synced with speech edits!
        for m in &mut self.markers {
            if m.sample >= end {
                m.sample -= delta;
            } else if m.sample > start {
                m.sample = start;
            }
        }

        // Collapse selection to splice point & move playhead there
        self.playhead = start;
        self.sel_start = start;
        self.sel_end = start;
        true
    }

    fn ripple_delete_on_track_raw(&mut self, track_idx: usize, start: u64, end: u64, xfade: u64) {
        let delta = end - start;
        let existing = std::mem::take(&mut self.tracks[track_idx].clips);
        let mut left_clips: Vec<TrackClip> = Vec::new();
        let mut right_clips: Vec<TrackClip> = Vec::new();

        for c in existing {
            if c.timeline_end() <= start {
                left_clips.push(c);
            } else if c.timeline_start >= end {
                let mut shifted = c;
                shifted.timeline_start -= delta;
                right_clips.push(shifted);
            } else {
                // Clip overlaps [start, end)
                if c.timeline_start < start {
                    let keep_len = start - c.timeline_start;
                    let mut left_part = c.clone();
                    left_part.length = keep_len;
                    left_part.fade_out_samples = 0;
                    left_clips.push(left_part);
                }
                if c.timeline_end() > end {
                    let cut_in = end - c.timeline_start;
                    let keep_len = c.timeline_end() - end;
                    let mut right_part = c;
                    right_part.id = self.alloc_id();
                    right_part.timeline_start = start;
                    right_part.source_offset += cut_in;
                    right_part.length = keep_len;
                    right_part.fade_in_samples = 0;
                    right_clips.push(right_part);
                }
            }
        }

        // Apply seamless broadcast micro-crossfade at the splice point (`start`)!
        if xfade > 0 {
            let left_touching = left_clips
                .iter_mut()
                .find(|c| c.timeline_end() == start);
            let right_touching = right_clips
                .iter_mut()
                .find(|c| c.timeline_start == start);

            if let (Some(lc), Some(rc)) = (left_touching, right_touching) {
                let half = (xfade / 2).max(1);
                // Check available handles in source buffers for a true overlapping crossfade
                let lc_avail_after = lc
                    .source
                    .len()
                    .saturating_sub(lc.source_offset + lc.length);
                let rc_avail_before = rc.source_offset;

                let ext_l = half.min(lc_avail_after).min(rc.length / 2);
                let ext_r = half.min(rc_avail_before).min(lc.length / 2);
                let overlap = ext_l + ext_r;

                if overlap >= 4 {
                    lc.length += ext_l;
                    lc.fade_out_samples = overlap;

                    rc.timeline_start = rc.timeline_start.saturating_sub(ext_r);
                    rc.source_offset -= ext_r;
                    rc.length += ext_r;
                    rc.fade_in_samples = overlap;
                } else {
                    // Fallback: micro fade-out/in right at the splice boundary
                    let mf = xfade.min(lc.length / 2).min(rc.length / 2);
                    lc.fade_out_samples = mf;
                    rc.fade_in_samples = mf;
                }
            }
        }

        left_clips.extend(right_clips);
        self.tracks[track_idx].clips = left_clips;
        self.tracks[track_idx].sort_clips();
        self.tracks[track_idx].automation.ripple_delete(start, end);
    }

    /// **Erase (`Ctrl+E`)**: Removes audio inside selection on ALL selected tracks leaving silence (no shifting).
    pub fn erase_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        self.push_undo();
        let targets = self.active_selected_tracks();
        for ti in targets {
            self.clear_range_on_track_raw(ti, start, end);
        }
        true
    }

    fn clear_range_on_track_raw(&mut self, track_idx: usize, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let xfade = (self.micro_crossfade_samples() / 2).max(16);
        let existing = std::mem::take(&mut self.tracks[track_idx].clips);
        let mut out = Vec::new();
        for c in existing {
            if c.timeline_end() <= start || c.timeline_start >= end {
                out.push(c);
            } else {
                if c.timeline_start < start {
                    let keep_len = start - c.timeline_start;
                    let mut left = c.clone();
                    left.length = keep_len;
                    left.fade_out_samples = xfade.min(keep_len / 2);
                    out.push(left);
                }
                if c.timeline_end() > end {
                    let cut_in = end - c.timeline_start;
                    let keep_len = c.timeline_end() - end;
                    let mut right = c;
                    right.id = self.alloc_id();
                    right.timeline_start = end;
                    right.source_offset += cut_in;
                    right.length = keep_len;
                    right.fade_in_samples = xfade.min(keep_len / 2);
                    out.push(right);
                }
            }
        }
        self.tracks[track_idx].clips = out;
        self.tracks[track_idx].sort_clips();
    }

    /// **Cut (`Cmd/Ctrl+X`)**: Copies selection to clipboard, then ripple deletes with micro-crossfade.
    pub fn cut_selection(&mut self) -> bool {
        if self.copy_selection() {
            self.ripple_delete_selection()
        } else {
            false
        }
    }

    /// **Copy (`Cmd/Ctrl+C`)**: Copies selection on all selected track(s) into clipboard.
    pub fn copy_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        let targets = self.active_selected_tracks();
        let base_t = targets.first().copied().unwrap_or(self.focused_track);
        let mut items = Vec::with_capacity(targets.len());
        for ti in targets {
            let buf = self.render_track_range(ti, start, end, false, "Clipboard");
            let mut auto = self.tracks[ti].automation.clone();
            auto.crop(start, end);
            items.push((ti - base_t, Arc::new(buf), auto));
        }
        if items.is_empty() {
            return false;
        }
        self.clipboard = Some(items);
        true
    }

    /// **Paste (`Cmd/Ctrl+V`)**: Inserts clipboard at playhead onto focused track (and subsequent tracks for multi-track clipboard).
    pub fn paste_at_playhead(&mut self) -> bool {
        let Some(items) = self.clipboard.clone() else {
            return false;
        };
        if items.is_empty() {
            return false;
        }
        let pos = self.playhead;
        let base_t = self.focused_track;
        let num_tracks = self.tracks.len();
        let max_len = items.iter().map(|(_, b, _)| b.len()).max().unwrap_or(0);
        if max_len == 0 {
            return false;
        }

        if items.len() == 1 {
            let (_, buf, _) = &items[0];
            self.insert_buffer_on_track(base_t, pos, buf.clone(), "Paste".to_string());
        } else {
            self.push_undo();
            let mut pasted_tracks = Vec::new();
            for (rel_t, buf, _) in &items {
                let target_t = base_t + *rel_t;
                if target_t < num_tracks && !buf.is_empty() {
                    self.insert_buffer_on_track_raw(
                        target_t,
                        pos,
                        buf.clone(),
                        "Paste".to_string(),
                        false,
                    );
                    pasted_tracks.push(target_t);
                }
            }
            // Shift any remaining non-pasted synced tracks once if any pasted track has Sync ON
            let any_synced = pasted_tracks.iter().any(|&ti| self.tracks[ti].sync);
            if any_synced {
                for other in 0..num_tracks {
                    if !pasted_tracks.contains(&other) && self.tracks[other].sync {
                        self.shift_synced_clips_right(other, pos, max_len);
                    }
                }
            }
        }
        self.playhead = pos + max_len;
        true
    }

    /// **Crop Both (`Ctrl+T`)**: Removes everything before `start` and after `end` on ALL selected tracks,
    /// moving the kept selection to `0`.
    pub fn crop_both_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        self.push_undo();
        let targets = self.active_selected_tracks();
        for t in targets {
            let existing = std::mem::take(&mut self.tracks[t].clips);
            let mut kept = Vec::new();
            for c in existing {
                if c.timeline_end() <= start || c.timeline_start >= end {
                    continue;
                }
                let clip_s = c.timeline_start.max(start);
                let clip_e = c.timeline_end().min(end);
                if clip_e > clip_s {
                    let offset_delta = clip_s - c.timeline_start;
                    let mut nc = c;
                    nc.timeline_start = clip_s - start;
                    nc.source_offset += offset_delta;
                    nc.length = clip_e - clip_s;
                    nc.fade_in_samples = nc.fade_in_samples.min(nc.length);
                    nc.fade_out_samples = nc.fade_out_samples.min(nc.length.saturating_sub(nc.fade_in_samples));
                    kept.push(nc);
                }
            }
            self.tracks[t].clips = kept;
            self.tracks[t].sort_clips();
            self.tracks[t].automation.crop(start, end);
        }

        let new_len = end - start;
        self.playhead = 0;
        self.sel_start = 0;
        self.sel_end = new_len;
        true
    }

    /// **Insert Silence (`0.2s`, `0.5s`, `1s`, `5s`, `10s`)** at Playhead on focused track,
    /// pushing everything to the right! Also pushes synced tracks if Sync is ON.
    pub fn insert_silence(&mut self, seconds: f64) {
        let samples = (seconds * self.sample_rate as f64).round() as u64;
        if samples == 0 {
            return;
        }
        self.push_undo();
        let pos = self.playhead;
        let t = self.focused_track;
        self.split_and_shift_track_right(t, pos, samples);

        let num_tracks = self.tracks.len();
        if self.tracks[t].sync {
            for other in 0..num_tracks {
                if other != t && self.tracks[other].sync {
                    self.shift_synced_clips_right(other, pos, samples);
                }
            }
        }

        // Shift markers at/after playhead
        for m in &mut self.markers {
            if m.sample >= pos {
                m.sample += samples;
            }
        }

        // Keep selection consistent if after playhead
        if self.sel_start >= pos {
            self.sel_start += samples;
        }
        if self.sel_end >= pos {
            self.sel_end += samples;
        }
    }

    // -------------------------------------------------------------------------
    // Pro Tools Volume Automation, +/- 1 dB Selection Nudge, Fade In/Out, Normalize
    // -------------------------------------------------------------------------

    /// Pro Tools 4-point +/- 1 dB selection gain nudge on focused track.
    pub fn nudge_selection_db(&mut self, delta_db: f32) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        self.push_undo();
        let ramp = ((0.010) * self.sample_rate as f64).round() as u64; // 10ms click-free ramp
        self.tracks[self.focused_track]
            .automation
            .nudge_selection(start, end, delta_db, ramp);
        true
    }

    /// QEP Fade In (`I`) on selection via volume automation curve.
    pub fn fade_in_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        self.push_undo();
        self.tracks[self.focused_track]
            .automation
            .apply_fade_in(start, end);
        true
    }

    /// QEP Fade Out (`O`) on selection via volume automation curve.
    pub fn fade_out_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        self.push_undo();
        self.tracks[self.focused_track]
            .automation
            .apply_fade_out(start, end);
        true
    }

    /// Peak Normalize selection (or whole focused track if no selection) to `target_db` (e.g. -3.0 dBFS).
    pub fn normalize_selection(&mut self, target_db: f32) -> bool {
        let t = self.focused_track;
        let track_end = self.tracks[t].end_sample();
        if track_end == 0 {
            return false;
        }
        let (start, end) = self.selection_range().unwrap_or((0, track_end));
        if end <= start {
            return false;
        }

        // Measure peak in range
        let rendered = self.render_track_range(t, start, end, true, "Normalized");
        let mut peak = 0.0_f32;
        for &s in &rendered.left {
            peak = peak.max(s.abs());
        }
        if let Some(ref rv) = rendered.right {
            for &s in rv {
                peak = peak.max(s.abs());
            }
        }
        if peak < 1e-6 {
            return false;
        }

        let target_lin = db_to_linear(target_db.clamp(-45.0, 0.0));
        let factor = target_lin / peak;

        let new_left: Vec<f32> = rendered
            .left
            .iter()
            .map(|&s| (s * factor).clamp(-1.0, 1.0))
            .collect();
        let new_right = rendered.right.as_ref().map(|rv| {
            rv.iter()
                .map(|&s| (s * factor).clamp(-1.0, 1.0))
                .collect::<Vec<f32>>()
        });

        self.push_undo();
        let buf_id = self.alloc_id();
        let new_buf = Arc::new(AudioBuffer::new(
            buf_id,
            format!("Norm ({:.1} dB)", target_db),
            self.sample_rate,
            new_left,
            new_right,
        ));

        self.clear_range_on_track_raw(t, start, end);
        // Reset automation in normalized range to 0 dB since it was baked into the normalized clip (exact QEP behavior)
        self.tracks[t]
            .automation
            .points
            .retain(|p| p.sample <= start || p.sample >= end);
        self.tracks[t].automation.set_point(start, 0.0);
        self.tracks[t].automation.set_point(end, 0.0);

        let clip_id = self.alloc_id();
        let xfade = (self.micro_crossfade_samples() / 2).min((end - start) / 4);
        self.tracks[t].clips.push(TrackClip {
            id: clip_id,
            name: format!("Normalized ({:.1}dB)", target_db),
            source: new_buf,
            timeline_start: start,
            source_offset: 0,
            length: end - start,
            gain_linear: 1.0,
            fade_in_samples: xfade,
            fade_out_samples: xfade,
            fade_in_curve: 0.0,
            fade_out_curve: 0.0,
            auto_fade_in: false,
            auto_fade_out: false,
            group_id: None,
            muted: false,
            fx: ClipFxSettings::default(),
        });
        self.tracks[t].sort_clips();
        true
    }

    // -------------------------------------------------------------------------
    // Clip List Extraction (`F9`, `Shift+F9`) & Mixdown
    // -------------------------------------------------------------------------

    /// `F9`: Copy current selection to Clip List.
    /// - Single selected track: renders that track `[start, end)`.
    /// - Multiple selected tracks: sums (mixes) all non-muted selected tracks `[start, end)`
    ///   (respecting Track Volume, Automation, Crossfades, 3-Band EQ & 1:2.4 Compressor)!
    pub fn copy_selection_to_clip_list(&mut self) -> Option<u64> {
        let (start, end) = self.selection_range()?;
        let tracks = self.active_selected_tracks();
        let (name, buf) = if tracks.len() <= 1 {
            let t = tracks.first().copied().unwrap_or(self.focused_track);
            let name = format!("Clip {}", self.clip_list.len() + 1);
            let buf = self.render_track_range(t, start, end, true, &name);
            (name, buf)
        } else {
            let label = self.selected_tracks_label();
            let name = format!("Sum {} ({})", label, self.clip_list.len() + 1);
            let buf = self.render_tracks_sum_range(&tracks, start, end, true, &name);
            (name, buf)
        };
        if buf.is_empty() {
            return None;
        }
        Some(self.add_to_clip_list(Arc::new(buf), Some(name), None))
    }

    /// `Shift+F9`: Copy Inverted Selection (everything EXCEPT `[start, end)`) to Clip List.
    /// Supports both single-track and multi-track sum when multiple tracks are selected.
    pub fn copy_inverted_selection_to_clip_list(&mut self) -> Option<u64> {
        let (start, end) = self.selection_range()?;
        let tracks = self.active_selected_tracks();
        let track_end = tracks
            .iter()
            .filter_map(|&ti| self.tracks.get(ti))
            .map(|tr| tr.end_sample())
            .max()
            .unwrap_or(0);
        if track_end == 0 {
            return None;
        }
        let part1 = if start > 0 {
            let b = if tracks.len() <= 1 {
                self.render_track_range(tracks[0], 0, start.min(track_end), true, "p1")
            } else {
                self.render_tracks_sum_range(&tracks, 0, start.min(track_end), true, "p1")
            };
            Some(b)
        } else {
            None
        };
        let part2 = if end < track_end {
            let b = if tracks.len() <= 1 {
                self.render_track_range(tracks[0], end, track_end, true, "p2")
            } else {
                self.render_tracks_sum_range(&tracks, end, track_end, true, "p2")
            };
            Some(b)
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
        if left.is_empty() {
            return None;
        }
        let name = if tracks.len() <= 1 {
            format!("InvClip {}", self.clip_list.len() + 1)
        } else {
            format!(
                "InvSum {} ({})",
                self.selected_tracks_label(),
                self.clip_list.len() + 1
            )
        };
        let id = self.alloc_id();
        let buf = AudioBuffer::new(
            id,
            name.clone(),
            self.sample_rate,
            left,
            if stereo { Some(right) } else { None },
        );
        Some(self.add_to_clip_list(Arc::new(buf), Some(name), None))
    }

    /// Render the summed mix of a subset of tracks over `[start, end)` into an `AudioBuffer`.
    /// Respects per-track Mute, Volume, Automation, Clip Crossfades, 3-Band EQ & 1:2.4 Compressor.
    pub fn render_tracks_sum_range(
        &mut self,
        track_indices: &[usize],
        start: u64,
        end: u64,
        apply_automation: bool,
        name: &str,
    ) -> AudioBuffer {
        let len = end.saturating_sub(start) as usize;
        let id = self.alloc_id();
        if len == 0 || track_indices.is_empty() {
            return AudioBuffer::new(id, name.to_string(), self.sample_rate, Vec::new(), None);
        }

        let valid_indices: Vec<usize> = track_indices
            .iter()
            .copied()
            .filter(|&ti| ti < self.tracks.len() && !self.tracks[ti].mute)
            .collect();

        let is_stereo = valid_indices.iter().any(|&ti| {
            (apply_automation
                && (self.tracks[ti].reverb.is_active()
                    || self.tracks[ti].delay.is_active()
                    || self.tracks[ti].pan.abs() > 1e-4))
                || self.tracks[ti].clips.iter().any(|c| {
                    c.timeline_end() > start
                        && c.timeline_start < end
                        && (c.source.is_stereo()
                            || (apply_automation
                                && c.fx.enabled
                                && (c.fx.pan.abs() > 1e-4
                                    || c.fx.delay.is_active()
                                    || c.fx.reverb.is_active())))
                })
        });

        let mut left = vec![0.0_f32; len];
        let mut right = if is_stereo {
            vec![0.0_f32; len]
        } else {
            Vec::new()
        };

        for &ti in &valid_indices {
            let track = &self.tracks[ti];
            let track_vol = if apply_automation {
                db_to_linear(track.volume_db)
            } else {
                1.0
            };
            let mut dsp = TrackChannelDsp::new(self.sample_rate);
            let has_dsp = apply_automation
                && (track.eq.is_active()
                    || track.comp.is_active()
                    || track.slm.is_active()
                    || track.limiter.is_active()
                    || track.delay.is_active()
                    || track.reverb.is_active());
            let (pan_l, pan_r) = pan_gains(track.pan);
            let mut clip_dsps: HashMap<u64, TrackChannelDsp> = HashMap::new();
            for c in &track.clips {
                if c.fx.has_dsp() {
                    clip_dsps.insert(c.id, TrackChannelDsp::new(self.sample_rate));
                }
            }

            for (i, pos) in (start..end).enumerate() {
                let mut l = 0.0_f32;
                let mut r = 0.0_f32;
                for c in &track.clips {
                    if pos >= c.timeline_start && pos < c.timeline_end() {
                        if let Some((mut cl, mut cr)) = c.sample_lr_at_timeline(pos) {
                            if apply_automation && c.fx.is_active() {
                                if c.fx.pan.abs() > 0.005 {
                                    let (cpl, cpr) = pan_gains(c.fx.pan);
                                    cl *= cpl;
                                    cr *= cpr;
                                }
                                if let Some(cdsp) = clip_dsps.get_mut(&c.id) {
                                    let (dl, dr) = cdsp.process_sample_full(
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
                            l += cl;
                            r += cr;
                        }
                    } else if c.timeline_start > pos {
                        break;
                    }
                }
                if apply_automation {
                    let g = track.automation.gain_at(pos) * track_vol;
                    l *= g * pan_l;
                    r *= g * pan_r;
                    if has_dsp {
                        let (pl, pr) = dsp.process_sample_channel(
                            l,
                            r,
                            track.eq,
                            track.comp,
                            track.slm,
                            track.delay,
                            track.reverb,
                            track.limiter,
                        );
                        l = pl;
                        r = pr;
                    }
                }
                left[i] += l;
                if is_stereo {
                    right[i] += r;
                }
            }
        }

        for i in 0..len {
            left[i] = left[i].clamp(-1.0, 1.0);
            if is_stereo {
                right[i] = right[i].clamp(-1.0, 1.0);
            }
        }

        AudioBuffer::new(
            id,
            name.to_string(),
            self.sample_rate,
            left,
            if is_stereo { Some(right) } else { None },
        )
    }

    /// Render a single track `[start, end)` into an `AudioBuffer`.
    pub fn render_track_range(
        &mut self,
        track_idx: usize,
        start: u64,
        end: u64,
        apply_automation: bool,
        name: &str,
    ) -> AudioBuffer {
        let len = end.saturating_sub(start) as usize;
        let id = self.alloc_id();
        if len == 0 {
            return AudioBuffer::new(id, name.to_string(), self.sample_rate, Vec::new(), None);
        }
        let track = &self.tracks[track_idx];
        let is_stereo = (apply_automation
            && (track.reverb.is_active() || track.delay.is_active() || track.pan.abs() > 1e-4))
            || track.clips.iter().any(|c| {
                c.timeline_end() > start
                    && c.timeline_start < end
                    && (c.source.is_stereo()
                        || (apply_automation
                            && c.fx.enabled
                            && (c.fx.pan.abs() > 1e-4
                                || c.fx.delay.is_active()
                                || c.fx.reverb.is_active())))
            });

        let mut left = vec![0.0_f32; len];
        let mut right = if is_stereo {
            vec![0.0_f32; len]
        } else {
            Vec::new()
        };

        let track_vol = if apply_automation {
            db_to_linear(track.volume_db)
        } else {
            1.0
        };
        let mut dsp = TrackChannelDsp::new(self.sample_rate);
        let mut clip_dsps: HashMap<u64, TrackChannelDsp> = HashMap::new();
        for c in &track.clips {
            if c.fx.has_dsp() {
                clip_dsps.insert(c.id, TrackChannelDsp::new(self.sample_rate));
            }
        }

        for (i, pos) in (start..end).enumerate() {
            let mut l = 0.0_f32;
            let mut r = 0.0_f32;
            for c in &track.clips {
                if let Some((mut cl, mut cr)) = c.sample_lr_at_timeline(pos) {
                    if apply_automation && c.fx.is_active() {
                        if c.fx.pan.abs() > 0.005 {
                            let (cpl, cpr) = pan_gains(c.fx.pan);
                            cl *= cpl;
                            cr *= cpr;
                        }
                        if let Some(cdsp) = clip_dsps.get_mut(&c.id) {
                            let (dl, dr) = cdsp.process_sample_full(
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
                    l += cl;
                    r += cr;
                }
            }
            if apply_automation {
                let g = track.automation.gain_at(pos) * track_vol;
                let (pan_l, pan_r) = pan_gains(track.pan);
                l *= g * pan_l;
                r *= g * pan_r;
                let (pl, pr) = dsp.process_sample_channel(
                    l,
                    r,
                    track.eq,
                    track.comp,
                    track.slm,
                    track.delay,
                    track.reverb,
                    track.limiter,
                );
                l = pl;
                r = pr;
            }
            left[i] = l.clamp(-1.0, 1.0);
            if is_stereo {
                right[i] = r.clamp(-1.0, 1.0);
            }
        }

        AudioBuffer::new(
            id,
            name.to_string(),
            self.sample_rate,
            left,
            if is_stereo { Some(right) } else { None },
        )
    }

    /// Render stereo mixdown of all tracks (respecting Mute/Solo, Track Volume, Automation, Crossfades, 3-Band EQ & 1:2.4 Compressor).
    pub fn render_mixdown(&mut self) -> AudioBuffer {
        let end = self.content_end();
        let len = end as usize;
        let id = self.alloc_id();
        if len == 0 {
            return AudioBuffer::new(
                id,
                format!("{}_mix", self.name),
                self.sample_rate,
                Vec::new(),
                None,
            );
        }

        let any_solo = self.tracks.iter().any(|t| t.solo);
        let mut left = vec![0.0_f32; len];
        let mut right = vec![0.0_f32; len];

        for track in &self.tracks {
            if track.mute || (any_solo && !track.solo) {
                continue;
            }
            let track_vol = db_to_linear(track.volume_db);
            let mut dsp = TrackChannelDsp::new(self.sample_rate);
            let has_dsp = track.eq.is_active()
                || track.comp.is_active()
                || track.slm.is_active()
                || track.limiter.is_active()
                || track.delay.is_active()
                || track.reverb.is_active()
                || track.clips.iter().any(|c| c.fx.is_active());
            let (pan_l, pan_r) = pan_gains(track.pan);
            let mut clip_dsps: HashMap<u64, TrackChannelDsp> = HashMap::new();
            for c in &track.clips {
                if c.fx.has_dsp() {
                    clip_dsps.insert(c.id, TrackChannelDsp::new(self.sample_rate));
                }
            }

            if !has_dsp {
                for c in &track.clips {
                    let cs = c.timeline_start.min(end);
                    let ce = c.timeline_end().min(end);
                    for pos in cs..ce {
                        if let Some((cl, cr)) = c.sample_lr_at_timeline(pos) {
                            let g = track.automation.gain_at(pos) * track_vol;
                            let idx = pos as usize;
                            left[idx] += cl * g * pan_l;
                            right[idx] += cr * g * pan_r;
                        }
                    }
                }
            } else {
                // Stateful sample-by-sample pass so Clip FX + Track DSP match real-time playback 100%!
                for pos in 0..end {
                    let mut tl = 0.0_f32;
                    let mut tr = 0.0_f32;
                    for c in &track.clips {
                        if pos >= c.timeline_start && pos < c.timeline_end() {
                            if let Some((mut cl, mut cr)) = c.sample_lr_at_timeline(pos) {
                                if c.fx.is_active() {
                                    if c.fx.pan.abs() > 0.005 {
                                        let (cpl, cpr) = pan_gains(c.fx.pan);
                                        cl *= cpl;
                                        cr *= cpr;
                                    }
                                    if let Some(cdsp) = clip_dsps.get_mut(&c.id) {
                                        let (dl, dr) = cdsp.process_sample_full(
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
                                tr += cr;
                            }
                        } else if c.timeline_start > pos {
                            break;
                        }
                    }
                    let g = track.automation.gain_at(pos) * track_vol;
                    let (pl, pr) = dsp.process_sample_channel(
                        tl * g * pan_l,
                        tr * g * pan_r,
                        track.eq,
                        track.comp,
                        track.slm,
                        track.delay,
                        track.reverb,
                        track.limiter,
                    );
                    let idx = pos as usize;
                    left[idx] += pl;
                    right[idx] += pr;
                }
            }
        }

        for i in 0..len {
            left[i] = left[i].clamp(-1.0, 1.0);
            right[i] = right[i].clamp(-1.0, 1.0);
        }

        AudioBuffer::new(
            id,
            format!("{}_mix", self.name),
            self.sample_rate,
            left,
            Some(right),
        )
    }

    /// Background-thread-safe renderer for summing 1..6 tracks over `[start, end)` with live `0..=1000` progress,
    /// passing the summed bus through the Stereo Out (`MasterBusDsp`: Volume + 3-Band EQ + 1:2.4 Comp + Limiter)!
    #[allow(clippy::too_many_arguments)]
    pub fn render_tracks_sum_range_bg(
        tracks: &[Track],
        track_indices: &[usize],
        sample_rate: u32,
        start: u64,
        end: u64,
        apply_automation: bool,
        master: Option<MasterBusSettings>,
        name: String,
        buf_id: u64,
        progress: Option<&Arc<AtomicU32>>,
        p_start: u32,
        p_end: u32,
    ) -> AudioBuffer {
        let len = end.saturating_sub(start) as usize;
        if len == 0 || track_indices.is_empty() {
            if let Some(p) = progress {
                p.store(p_end.min(1000), Ordering::Relaxed);
            }
            return AudioBuffer::new(buf_id, name, sample_rate, Vec::new(), None);
        }

        let valid_indices: Vec<usize> = track_indices
            .iter()
            .copied()
            .filter(|&ti| ti < tracks.len() && (track_indices.len() == 1 || !tracks[ti].mute))
            .collect();

        let is_stereo = valid_indices.iter().any(|&ti| {
            (apply_automation
                && (tracks[ti].reverb.is_active()
                    || tracks[ti].delay.is_active()
                    || tracks[ti].pan.abs() > 1e-4))
                || tracks[ti].clips.iter().any(|c| {
                    c.timeline_end() > start
                        && c.timeline_start < end
                        && (c.source.is_stereo()
                            || (apply_automation
                                && c.fx.enabled
                                && (c.fx.pan.abs() > 1e-4
                                    || c.fx.delay.is_active()
                                    || c.fx.reverb.is_active())))
                })
        });

        let mut left = vec![0.0_f32; len];
        let mut right = if is_stereo {
            vec![0.0_f32; len]
        } else {
            Vec::new()
        };

        let total_work = (valid_indices.len().max(1) as u64) * (len as u64);
        let span = p_end.saturating_sub(p_start) as u64;

        for (t_step, &ti) in valid_indices.iter().enumerate() {
            let track = &tracks[ti];
            let track_vol = if apply_automation {
                db_to_linear(track.volume_db)
            } else {
                1.0
            };
            let mut dsp = TrackChannelDsp::new(sample_rate);
            let has_dsp = apply_automation
                && (track.eq.is_active()
                    || track.comp.is_active()
                    || track.slm.is_active()
                    || track.limiter.is_active()
                    || track.delay.is_active()
                    || track.reverb.is_active());
            let (pan_l, pan_r) = pan_gains(track.pan);
            let mut clip_dsps: HashMap<u64, TrackChannelDsp> = HashMap::new();
            for c in &track.clips {
                if c.fx.has_dsp() {
                    clip_dsps.insert(c.id, TrackChannelDsp::new(sample_rate));
                }
            }
            let base_done = t_step as u64 * len as u64;

            for (i, pos) in (start..end).enumerate() {
                if let Some(p) = progress {
                    if (i & 0x3FFF) == 0 && total_work > 0 {
                        let done = base_done + i as u64;
                        let v = p_start + ((done * span) / total_work) as u32;
                        p.store(v.min(p_end), Ordering::Relaxed);
                    }
                }
                let mut l = 0.0_f32;
                let mut r = 0.0_f32;
                for c in &track.clips {
                    if pos >= c.timeline_start && pos < c.timeline_end() {
                        if let Some((mut cl, mut cr)) = c.sample_lr_at_timeline(pos) {
                            if apply_automation && c.fx.is_active() {
                                if c.fx.pan.abs() > 0.005 {
                                    let (cpl, cpr) = pan_gains(c.fx.pan);
                                    cl *= cpl;
                                    cr *= cpr;
                                }
                                if let Some(cdsp) = clip_dsps.get_mut(&c.id) {
                                    let (dl, dr) = cdsp.process_sample_full(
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
                            l += cl;
                            r += cr;
                        }
                    } else if c.timeline_start > pos {
                        break;
                    }
                }
                if apply_automation {
                    let g = track.automation.gain_at(pos) * track_vol;
                    l *= g * pan_l;
                    r *= g * pan_r;
                    if has_dsp {
                        let (pl, pr) = dsp.process_sample_channel(
                            l,
                            r,
                            track.eq,
                            track.comp,
                            track.slm,
                            track.delay,
                            track.reverb,
                            track.limiter,
                        );
                        l = pl;
                        r = pr;
                    }
                }
                left[i] += l;
                if is_stereo {
                    right[i] += r;
                }
            }
        }

        // Apply Stereo Out (Master Bus: Volume + 3-Band EQ + 1:2.4 Comp + Broadcast Limiter)
        if let Some(m_cfg) = master {
            if m_cfg.is_active() {
                let mut m_dsp = MasterBusDsp::new(sample_rate);
                if is_stereo {
                    for i in 0..len {
                        let (ol, or) = m_dsp.process_sample(left[i], right[i], m_cfg);
                        left[i] = ol.clamp(-1.0, 1.0);
                        right[i] = or.clamp(-1.0, 1.0);
                    }
                } else {
                    for i in 0..len {
                        let (ol, _) = m_dsp.process_sample(left[i], left[i], m_cfg);
                        left[i] = ol.clamp(-1.0, 1.0);
                    }
                }
            } else {
                for i in 0..len {
                    left[i] = left[i].clamp(-1.0, 1.0);
                    if is_stereo {
                        right[i] = right[i].clamp(-1.0, 1.0);
                    }
                }
            }
        } else {
            for i in 0..len {
                left[i] = left[i].clamp(-1.0, 1.0);
                if is_stereo {
                    right[i] = right[i].clamp(-1.0, 1.0);
                }
            }
        }
        if let Some(p) = progress {
            p.store(p_end.min(1000), Ordering::Relaxed);
        }

        AudioBuffer::new(
            buf_id,
            name,
            sample_rate,
            left,
            if is_stereo { Some(right) } else { None },
        )
    }

    /// Background-thread-safe mono extractor (Left / Right / Both) with live progress!
    pub fn extract_mono_buffer_bg(
        buf: &AudioBuffer,
        src: MonoSource,
        base_name: &str,
        new_id: u64,
        progress: Option<&Arc<AtomicU32>>,
        p_start: u32,
        p_end: u32,
    ) -> Arc<AudioBuffer> {
        let len = buf.left.len();
        let span = p_end.saturating_sub(p_start) as u64;
        let mono_samples: Vec<f32> = match src {
            MonoSource::Left => buf.left.clone(),
            MonoSource::Right => buf.right.clone().unwrap_or_else(|| buf.left.clone()),
            MonoSource::Both => {
                if let Some(ref rv) = buf.right {
                    let mut out = Vec::with_capacity(len);
                    for (i, &l) in buf.left.iter().enumerate() {
                        if let Some(p) = progress {
                            if (i & 0x3FFF) == 0 && len > 0 {
                                let v = p_start + ((i as u64 * span) / len as u64) as u32;
                                p.store(v.min(p_end), Ordering::Relaxed);
                            }
                        }
                        out.push(0.5 * (l + rv.get(i).copied().unwrap_or(0.0)));
                    }
                    out
                } else {
                    buf.left.clone()
                }
            }
        };
        let tag = match src {
            MonoSource::Left => "L",
            MonoSource::Right => "R",
            MonoSource::Both => "Mix",
        };
        let temp_name = format!("{}_{}_mono_{}", base_name, tag, new_id);
        let out = Arc::new(AudioBuffer::new(
            new_id,
            temp_name,
            buf.sample_rate,
            mono_samples,
            None,
        ));
        if let Some(p) = progress {
            p.store(p_end.min(1000), Ordering::Relaxed);
        }
        out
    }

    // -------------------------------------------------------------------------
    // Moving Clips (with QEP Sync & Snap)
    // -------------------------------------------------------------------------

    #[allow(dead_code)]
    pub fn move_clip(
        &mut self,
        from_track: usize,
        clip_id: u64,
        to_track: usize,
        new_start: u64,
    ) {
        self.move_clip_inner(from_track, clip_id, to_track, new_start, true);
    }

    pub fn move_clip_no_undo(
        &mut self,
        from_track: usize,
        clip_id: u64,
        to_track: usize,
        new_start: u64,
    ) {
        self.move_clip_inner(from_track, clip_id, to_track, new_start, false);
    }

    fn move_clip_inner(
        &mut self,
        from_track: usize,
        clip_id: u64,
        mut to_track: usize,
        mut new_start: u64,
        record_undo: bool,
    ) {
        let num_tracks = self.tracks.len();
        if from_track >= num_tracks || to_track >= num_tracks {
            return;
        }
        let Some(pos_idx) = self.tracks[from_track]
            .clips
            .iter()
            .position(|c| c.id == clip_id)
        else {
            return;
        };

        // QEP Sync rule #6: When Sync is ON, move is only allowed along the original track
        let synced = self.tracks[from_track].sync;
        if synced {
            to_track = from_track;
        }

        let orig_start = self.tracks[from_track].clips[pos_idx].timeline_start;
        let clip_len = self.tracks[from_track].clips[pos_idx].length;

        // QEP Snap rule: prevent overlapping existing clips on target track
        if self.snap_enabled {
            for c in &self.tracks[to_track].clips {
                if c.id == clip_id {
                    continue;
                }
                let overlaps = new_start < c.timeline_end() && (new_start + clip_len) > c.timeline_start;
                if overlaps {
                    let mid = c.timeline_start + c.length / 2;
                    if new_start + clip_len / 2 < mid {
                        new_start = c.timeline_start.saturating_sub(clip_len);
                    } else {
                        new_start = c.timeline_end();
                    }
                }
            }
        }

        if from_track == to_track && new_start == orig_start {
            return;
        }

        if record_undo {
            self.push_undo();
        }
        let mut clip = self.tracks[from_track].clips.remove(pos_idx);
        clip.timeline_start = new_start;

        // Sync movement of subsequent clips on synced tracks
        if synced {
            if new_start > orig_start {
                let delta = new_start - orig_start;
                for c in &mut self.tracks[from_track].clips {
                    if c.timeline_start >= orig_start {
                        c.timeline_start += delta;
                    }
                }
                for other in 0..num_tracks {
                    if other != from_track && self.tracks[other].sync {
                        for c in &mut self.tracks[other].clips {
                            if c.timeline_start >= orig_start {
                                c.timeline_start += delta;
                            }
                        }
                    }
                }
            } else {
                let delta = orig_start - new_start;
                for c in &mut self.tracks[from_track].clips {
                    if c.timeline_start >= orig_start {
                        c.timeline_start = c.timeline_start.saturating_sub(delta);
                    }
                }
                for other in 0..num_tracks {
                    if other != from_track && self.tracks[other].sync {
                        for c in &mut self.tracks[other].clips {
                            if c.timeline_start >= orig_start {
                                c.timeline_start = c.timeline_start.saturating_sub(delta);
                            }
                        }
                    }
                }
            }
        }

        self.tracks[to_track].clips.push(clip);
        self.tracks[to_track].sort_clips();
        self.apply_overlap_crossfades_on_track(to_track);
        if from_track != to_track {
            self.apply_overlap_crossfades_on_track(from_track);
        }
    }

    /// Recompute automatic overlap crossfades across all clips on `track_idx`.
    /// When `auto_overlap_xfade` is enabled, overlapping clip boundaries crossfade across the exact
    /// overlap duration; when disabled, overlaps clamp to `micro_crossfade_ms`.
    /// Manual corner fades (`auto_fade_in/out == false`) are never overwritten.
    pub fn apply_overlap_crossfades_on_track(&mut self, track_idx: usize) {
        if track_idx >= self.tracks.len() {
            return;
        }
        let auto_match = self.auto_overlap_xfade;
        let max_fixed = self.micro_crossfade_samples();
        let clips = &mut self.tracks[track_idx].clips;
        clips.sort_by_key(|c| (c.timeline_start, c.timeline_end()));

        // Clear previous auto-overlap fades before recomputing active overlaps
        for c in clips.iter_mut() {
            if c.auto_fade_in {
                c.fade_in_samples = 0;
                c.auto_fade_in = false;
            }
            if c.auto_fade_out {
                c.fade_out_samples = 0;
                c.auto_fade_out = false;
            }
        }

        let n = clips.len();
        for i in 0..n {
            for j in (i + 1)..n {
                let end_i = clips[i].timeline_end();
                let start_j = clips[j].timeline_start;
                if start_j >= end_i {
                    break;
                }
                let end_j = clips[j].timeline_end();
                // True transition overlap where earlier clip ends inside later clip
                if end_j > end_i && start_j > clips[i].timeline_start {
                    let overlap = end_i - start_j;
                    let xf = if auto_match {
                        overlap
                    } else {
                        overlap.min(max_fixed)
                    };
                    if xf > 0 {
                        if clips[i].auto_fade_out || clips[i].fade_out_samples == 0 {
                            let cap = clips[i].length.saturating_sub(clips[i].fade_in_samples);
                            let dur = xf.min(cap);
                            if dur > 0 {
                                clips[i].fade_out_samples = dur;
                                clips[i].auto_fade_out = true;
                            }
                        }
                        if clips[j].auto_fade_in || clips[j].fade_in_samples == 0 {
                            let cap = clips[j].length.saturating_sub(clips[j].fade_out_samples);
                            let dur = xf.min(cap);
                            if dur > 0 {
                                clips[j].fade_in_samples = dur;
                                clips[j].auto_fade_in = true;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Recompute automatic overlap crossfades on every track in the project.
    pub fn recompute_all_overlap_crossfades(&mut self) {
        let n = self.tracks.len();
        for t in 0..n {
            self.apply_overlap_crossfades_on_track(t);
        }
    }

    /// Move a group of clips `(clip_id, orig_track, cur_track, orig_start)` atomically by
    /// `(delta_samples, delta_track)` without pushing Undo (caller pushes Undo once per drag).
    /// Updates `cur_track` in-place for each moved item and recomputes overlap crossfades.
    pub fn move_clip_group_no_undo(
        &mut self,
        items: &mut [(u64, usize, usize, u64)],
        delta_samples: i64,
        delta_track: isize,
    ) {
        let num_tracks = self.tracks.len();
        if items.is_empty() || num_tracks == 0 {
            return;
        }
        let mut extracted: Vec<(usize, TrackClip)> = Vec::with_capacity(items.len());
        let mut touched_tracks: Vec<usize> = Vec::new();

        for item in items.iter_mut() {
            let (clip_id, orig_track, cur_track, orig_start) = *item;
            if cur_track >= num_tracks {
                continue;
            }
            let Some(pos_idx) = self.tracks[cur_track]
                .clips
                .iter()
                .position(|c| c.id == clip_id)
            else {
                continue;
            };
            let target_track = (orig_track as isize + delta_track)
                .clamp(0, (num_tracks - 1) as isize) as usize;
            let target_start = (orig_start as i64 + delta_samples).max(0) as u64;

            if !touched_tracks.contains(&cur_track) {
                touched_tracks.push(cur_track);
            }
            if !touched_tracks.contains(&target_track) {
                touched_tracks.push(target_track);
            }

            let mut clip = self.tracks[cur_track].clips.remove(pos_idx);
            clip.timeline_start = target_start;
            item.2 = target_track;
            extracted.push((target_track, clip));
        }

        for (target_track, clip) in extracted {
            self.tracks[target_track].clips.push(clip);
        }
        for t in touched_tracks {
            self.tracks[t].sort_clips();
            self.apply_overlap_crossfades_on_track(t);
        }
    }

    // -------------------------------------------------------------------------
    // Recording Commit (`Insert` vs `Overwrite`) — Single & Multi-Track
    // -------------------------------------------------------------------------

    #[allow(dead_code)]
    pub fn commit_recording(
        &mut self,
        track_idx: usize,
        start_sample: u64,
        buffer: Arc<AudioBuffer>,
        mode: RecordMode,
    ) {
        self.commit_multi_recording(&[(track_idx, start_sample, buffer)], mode);
    }

    /// Commit one or more simultaneously recorded tracks in a SINGLE Undo step!
    pub fn commit_multi_recording(
        &mut self,
        recordings: &[(usize, u64, Arc<AudioBuffer>)],
        mode: RecordMode,
    ) {
        let num_tracks = self.tracks.len();
        let valid: Vec<&(usize, u64, Arc<AudioBuffer>)> = recordings
            .iter()
            .filter(|(t, _, b)| *t < num_tracks && !b.is_empty())
            .collect();
        if valid.is_empty() {
            return;
        }
        self.push_undo();

        // For Insert mode with markers/synced non-recorded tracks, shift once by max take length
        let mut shifted_other_synced = false;
        let recorded_mask: u32 = valid.iter().fold(0_u32, |acc, (t, _, _)| acc | (1_u32 << *t));

        for &(track_idx, start_sample, ref buffer) in valid {
            let len = buffer.len();
            let xfade = (self.micro_crossfade_samples() / 2).min(len / 4);

            match mode {
                RecordMode::Overwrite => {
                    self.clear_range_on_track_raw(track_idx, start_sample, start_sample + len);
                }
                RecordMode::Insert => {
                    self.split_and_shift_track_right(track_idx, start_sample, len);
                    if !shifted_other_synced && self.tracks[track_idx].sync {
                        shifted_other_synced = true;
                        for other in 0..num_tracks {
                            if (recorded_mask & (1 << other)) == 0 && self.tracks[other].sync {
                                self.shift_synced_clips_right(other, start_sample, len);
                            }
                        }
                        for m in &mut self.markers {
                            if m.sample > start_sample {
                                m.sample += len;
                            }
                        }
                    }
                }
            }

            let clip_id = self.alloc_id();
            self.tracks[track_idx].clips.push(TrackClip {
                id: clip_id,
                name: buffer.name.clone(),
                source: buffer.clone(),
                timeline_start: start_sample,
                source_offset: 0,
                length: len,
                gain_linear: 1.0,
                fade_in_samples: xfade,
                fade_out_samples: xfade,
                fade_in_curve: 0.0,
                fade_out_curve: 0.0,
                auto_fade_in: false,
                auto_fade_out: false,
                group_id: None,
                muted: false,
                fx: ClipFxSettings::default(),
            });
            self.tracks[track_idx].sort_clips();
        }
    }

    // -------------------------------------------------------------------------
    // Markers (`M`, `J`, `K`, Record from Next Marker)
    // -------------------------------------------------------------------------

    pub fn add_marker(&mut self, sample: u64, label: Option<String>) -> u64 {
        // Avoid exact duplicate within 10ms
        let tol = self.sample_rate as u64 / 100;
        if let Some(existing) = self
            .markers
            .iter()
            .find(|m| m.sample.abs_diff(sample) <= tol)
        {
            return existing.id;
        }
        self.push_undo();
        let id = self.alloc_id();
        let lbl = label.unwrap_or_else(|| format!("M{}", self.markers.len() + 1));
        self.markers.push(Marker {
            id,
            sample,
            label: lbl,
        });
        self.markers.sort_by_key(|m| m.sample);
        id
    }

    pub fn remove_marker_by_id(&mut self, id: u64) {
        if self.markers.iter().any(|m| m.id == id) {
            self.push_undo();
            self.markers.retain(|m| m.id != id);
        }
    }

    pub fn clear_all_markers(&mut self) -> usize {
        let n = self.markers.len();
        if n == 0 {
            return 0;
        }
        self.push_undo();
        self.markers.clear();
        n
    }

    pub fn prev_marker(&self, from: u64) -> Option<u64> {
        self.markers
            .iter()
            .rev()
            .find(|m| m.sample < from)
            .map(|m| m.sample)
    }

    pub fn next_marker(&self, from: u64) -> Option<u64> {
        self.markers
            .iter()
            .find(|m| m.sample > from)
            .map(|m| m.sample)
    }

    /// Used by **Record from Marker**: finds the first marker at or strictly after `playhead`.
    pub fn next_marker_for_punch_in(&self, playhead: u64) -> Option<u64> {
        self.markers
            .iter()
            .find(|m| m.sample >= playhead)
            .map(|m| m.sample)
    }

    // -------------------------------------------------------------------------
    // Selection helpers (`Shift+A`, `Ctrl+A`, `Shift+PgUp/PgDn`)
    // -------------------------------------------------------------------------

    pub fn select_current_clip(&mut self) -> bool {
        let t = self.focused_track;
        let ph = self.playhead;
        let clip = self.tracks[t]
            .clips
            .iter()
            .find(|c| ph >= c.timeline_start && ph <= c.timeline_end())
            .or_else(|| self.tracks[t].clips.first());
        if let Some(c) = clip {
            self.sel_start = c.timeline_start;
            self.sel_end = c.timeline_end();
            true
        } else {
            false
        }
    }

    pub fn select_all_on_track(&mut self) {
        let sel = self.active_selected_tracks();
        let start = sel
            .iter()
            .filter_map(|&ti| self.tracks.get(ti))
            .flat_map(|tr| tr.clips.iter().map(|c| c.timeline_start))
            .min()
            .unwrap_or(0);
        let end = sel
            .iter()
            .filter_map(|&ti| self.tracks.get(ti))
            .map(|tr| tr.end_sample())
            .max()
            .unwrap_or(0);
        self.sel_start = start;
        self.sel_end = end;
    }

    pub fn jump_prev_clip(&mut self) {
        let ph = self.playhead;
        if let Some(c) = self.tracks[self.focused_track]
            .clips
            .iter()
            .rev()
            .find(|c| c.timeline_start < ph)
        {
            self.playhead = c.timeline_start;
        } else {
            self.playhead = 0;
        }
    }

    pub fn jump_next_clip(&mut self) {
        let ph = self.playhead;
        if let Some(c) = self.tracks[self.focused_track]
            .clips
            .iter()
            .find(|c| c.timeline_start > ph)
        {
            self.playhead = c.timeline_start;
        }
    }

    pub fn toggle_sync_all(&mut self) {
        let all_on = self.tracks.iter().all(|t| t.sync);
        for t in &mut self.tracks {
            t.sync = !all_on;
        }
    }

    /// Clear all clips and automation on a specific track (with Undo).
    pub fn clear_track(&mut self, track_idx: usize) {
        if track_idx >= self.tracks.len() {
            return;
        }
        if self.tracks[track_idx].clips.is_empty() && self.tracks[track_idx].automation.points.is_empty() {
            return;
        }
        self.push_undo();
        self.tracks[track_idx].clips.clear();
        self.tracks[track_idx].automation.points.clear();
    }

    /// Shift all clips and automation on a track by `delta` signed samples (clamped so earliest clip >= 0).
    pub fn shift_whole_track_no_undo(&mut self, track_idx: usize, delta: i64) {
        if track_idx >= self.tracks.len() || delta == 0 {
            return;
        }
        let min_start = self.tracks[track_idx]
            .clips
            .iter()
            .map(|c| c.timeline_start)
            .min()
            .unwrap_or(0);
        let eff_delta = if delta < 0 {
            let max_left = min_start as i64;
            delta.max(-max_left)
        } else {
            delta
        };
        if eff_delta == 0 {
            return;
        }
        for c in &mut self.tracks[track_idx].clips {
            c.timeline_start = (c.timeline_start as i64 + eff_delta).max(0) as u64;
        }
        for p in &mut self.tracks[track_idx].automation.points {
            p.sample = (p.sample as i64 + eff_delta).max(0) as u64;
        }
        self.tracks[track_idx].sort_clips();
        self.tracks[track_idx].automation.sort_dedup();
    }

    /// Extract a mono `AudioBuffer` from Left, Right, or Both channels of `buf` with a clean temp name.
    fn extract_mono_buffer(&mut self, buf: &AudioBuffer, src: MonoSource, base_name: &str) -> Arc<AudioBuffer> {
        let mono_samples: Vec<f32> = match src {
            MonoSource::Left => buf.left.clone(),
            MonoSource::Right => buf.right.clone().unwrap_or_else(|| buf.left.clone()),
            MonoSource::Both => {
                if let Some(ref rv) = buf.right {
                    buf.left
                        .iter()
                        .enumerate()
                        .map(|(i, &l)| 0.5 * (l + rv.get(i).copied().unwrap_or(0.0)))
                        .collect()
                } else {
                    buf.left.clone()
                }
            }
        };
        let tag = match src {
            MonoSource::Left => "L",
            MonoSource::Right => "R",
            MonoSource::Both => "Mix",
        };
        let new_id = self.alloc_id();
        let temp_name = format!("{}_{}_mono_{}", base_name, tag, new_id);
        Arc::new(AudioBuffer::new(
            new_id,
            temp_name,
            buf.sample_rate,
            mono_samples,
            None,
        ))
    }

    /// Make Mono From a single clip (Left / Right / Both) -> adds a new mono item to the Clip List
    /// without altering the original clip on the timeline (authentic QEP behavior).
    pub fn make_clip_mono_to_clip_list(
        &mut self,
        track_idx: usize,
        clip_id: u64,
        src: MonoSource,
    ) -> Option<String> {
        if track_idx >= self.tracks.len() {
            return None;
        }
        let clip = self.tracks[track_idx]
            .clips
            .iter()
            .find(|c| c.id == clip_id)?
            .clone();

        // Slice exact visible region of the clip
        let s0 = clip.source_offset as usize;
        let s1 = (clip.source_offset + clip.length).min(clip.source.len()) as usize;
        if s1 <= s0 {
            return None;
        }
        let slice_l = clip.source.left[s0..s1].to_vec();
        let slice_r = clip
            .source
            .right
            .as_ref()
            .map(|rv| rv[s0..s1.min(rv.len())].to_vec());
        let tmp_id = self.alloc_id();
        let slice_buf = AudioBuffer::new(
            tmp_id,
            clip.name.clone(),
            clip.source.sample_rate,
            slice_l,
            slice_r,
        );

        let mono_buf = self.extract_mono_buffer(&slice_buf, src, &clip.name);
        let name = mono_buf.name.clone();
        self.add_to_clip_list(mono_buf, Some(name.clone()), None);
        Some(name)
    }

    /// Make Mono From an entire track (Left / Right / Both) -> renders the track and adds a new mono
    /// item to the Clip List without modifying the track.
    pub fn make_track_mono_to_clip_list(
        &mut self,
        track_idx: usize,
        src: MonoSource,
    ) -> Option<String> {
        if track_idx >= self.tracks.len() {
            return None;
        }
        let end = self.tracks[track_idx].end_sample();
        if end == 0 {
            return None;
        }
        let base_name = format!("T{}_{}", track_idx + 1, self.tracks[track_idx].name.replace(' ', ""));
        let rendered = self.render_track_range(track_idx, 0, end, true, &base_name);
        if rendered.is_empty() {
            return None;
        }
        let mono_buf = self.extract_mono_buffer(&rendered, src, &base_name);
        let name = mono_buf.name.clone();
        self.add_to_clip_list(mono_buf, Some(name.clone()), None);
        Some(name)
    }

    /// Destructively bake the track's Broadcast Soft Limiter (`SLM`) into all clips on `track_idx`
    /// in a single Undo step so the user visually sees the flattened waveform right on the timeline
    /// (ready for Peak Normalize `Q`), then resets `track.slm.enabled = false` to avoid double processing.
    pub fn bake_soft_limiter_on_track(&mut self, track_idx: usize) -> bool {
        if track_idx >= self.tracks.len() || self.tracks[track_idx].clips.is_empty() {
            return false;
        }
        let mut slm_cfg = self.tracks[track_idx].slm;
        slm_cfg.enabled = true;
        if slm_cfg.amount <= 0.005 {
            slm_cfg.amount = 0.65;
        }

        self.push_undo();
        let sr = self.sample_rate;
        let orig_clips = self.tracks[track_idx].clips.clone();
        let mut new_clips = Vec::with_capacity(orig_clips.len());

        for mut clip in orig_clips {
            let len = clip.length as usize;
            if len == 0 {
                new_clips.push(clip);
                continue;
            }
            let is_stereo = clip.source.is_stereo();
            let mut out_l = Vec::with_capacity(len);
            let mut out_r = if is_stereo {
                Vec::with_capacity(len)
            } else {
                Vec::new()
            };
            let mut dsp = TrackSoftLimiterDsp::new(sr);
            let gain = clip.gain_linear as f64;
            let off = clip.source_offset as usize;
            for i in 0..len {
                let (sl, sr_v) = clip.source.sample_lr(off + i);
                let (pl, pr) = dsp.process_sample(sl as f64 * gain, sr_v as f64 * gain, slm_cfg);
                out_l.push(pl as f32);
                if is_stereo {
                    out_r.push(pr as f32);
                }
            }
            let buf_id = self.alloc_id();
            let new_buf = Arc::new(AudioBuffer::new(
                buf_id,
                clip.name.clone(),
                sr,
                out_l,
                if is_stereo { Some(out_r) } else { None },
            ));
            clip.source = new_buf;
            clip.source_offset = 0;
            clip.gain_linear = 1.0;
            new_clips.push(clip);
        }

        self.tracks[track_idx].clips = new_clips;
        self.tracks[track_idx].slm.enabled = false;
        true
    }

    /// Duplicate a specific clip right after itself on the same track.
    pub fn duplicate_clip(&mut self, track_idx: usize, clip_id: u64) -> bool {
        if track_idx >= self.tracks.len() {
            return false;
        }
        let Some(orig) = self.tracks[track_idx]
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .cloned()
        else {
            return false;
        };
        let insert_pos = orig.timeline_end();
        self.push_undo();
        let new_id = self.alloc_id();
        let mut copy = orig;
        copy.id = new_id;
        copy.timeline_start = insert_pos;
        copy.group_id = None;
        copy.auto_fade_in = false;
        copy.auto_fade_out = false;
        self.tracks[track_idx].clips.push(copy);
        self.tracks[track_idx].sort_clips();
        true
    }

    // -------------------------------------------------------------------------
    // Clip Groups & Option/Alt-Drag Duplication
    // -------------------------------------------------------------------------

    /// Return all `(track_idx, clip_id)` pairs belonging to `group_id`.
    pub fn clips_in_group(&self, group_id: u64) -> Vec<(usize, u64)> {
        let mut out = Vec::new();
        for (ti, tr) in self.tracks.iter().enumerate() {
            for c in &tr.clips {
                if c.group_id == Some(group_id) {
                    out.push((ti, c.id));
                }
            }
        }
        out
    }

    /// Return the `group_id` of a specific clip, if grouped.
    pub fn clip_group_id(&self, track_idx: usize, clip_id: u64) -> Option<u64> {
        self.tracks
            .get(track_idx)?
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .and_then(|c| c.group_id)
    }

    /// Clean up any Clip Group that has fewer than 2 remaining members.
    fn cleanup_singleton_groups(&mut self) {
        let mut counts: HashMap<u64, usize> = HashMap::new();
        for tr in &self.tracks {
            for c in &tr.clips {
                if let Some(gid) = c.group_id {
                    *counts.entry(gid).or_insert(0) += 1;
                }
            }
        }
        for tr in &mut self.tracks {
            for c in &mut tr.clips {
                if let Some(gid) = c.group_id {
                    if counts.get(&gid).copied().unwrap_or(0) < 2 {
                        c.group_id = None;
                    }
                }
            }
        }
    }

    /// Group 2 or more clips (across 1 or multiple tracks) into a new synchronized Clip Group.
    /// Returns `Some(new_group_id)` on success.
    pub fn group_clips(&mut self, targets: &[(usize, u64)]) -> Option<u64> {
        let mut valid: Vec<(usize, u64)> = Vec::new();
        for &(ti, cid) in targets {
            if ti < self.tracks.len()
                && self.tracks[ti].clips.iter().any(|c| c.id == cid)
                && !valid.contains(&(ti, cid))
            {
                valid.push((ti, cid));
            }
        }
        if valid.len() < 2 {
            return None;
        }
        self.push_undo();
        let gid = self.alloc_id();
        for (ti, cid) in valid {
            if let Some(c) = self.tracks[ti].clips.iter_mut().find(|c| c.id == cid) {
                c.group_id = Some(gid);
            }
        }
        self.cleanup_singleton_groups();
        Some(gid)
    }

    /// Remove a single clip from its Clip Group (leaves other group members intact;
    /// auto-dissolves if only 1 clip remains in that group).
    pub fn remove_clip_from_group(&mut self, track_idx: usize, clip_id: u64) -> bool {
        if self.clip_group_id(track_idx, clip_id).is_none() {
            return false;
        }
        self.push_undo();
        if let Some(c) = self.tracks[track_idx]
            .clips
            .iter_mut()
            .find(|c| c.id == clip_id)
        {
            c.group_id = None;
        }
        self.cleanup_singleton_groups();
        true
    }

    /// Dissolve an entire Clip Group, clearing `group_id` on all its members.
    pub fn ungroup_clip_group(&mut self, group_id: u64) -> usize {
        let members = self.clips_in_group(group_id);
        if members.is_empty() {
            return 0;
        }
        self.push_undo();
        for (ti, cid) in &members {
            if let Some(c) = self.tracks[*ti].clips.iter_mut().find(|c| c.id == *cid) {
                c.group_id = None;
            }
        }
        members.len()
    }

    /// Delete a specific list of `(track_idx, clip_id)` clips in a single Undo step.
    pub fn delete_clips_list(&mut self, targets: &[(usize, u64)]) -> usize {
        let mut valid: Vec<(usize, u64)> = Vec::new();
        for &(ti, cid) in targets {
            if ti < self.tracks.len()
                && self.tracks[ti].clips.iter().any(|c| c.id == cid)
                && !valid.contains(&(ti, cid))
            {
                valid.push((ti, cid));
            }
        }
        if valid.is_empty() {
            return 0;
        }
        self.push_undo();
        let mut touched: Vec<usize> = Vec::new();
        for (ti, cid) in &valid {
            self.tracks[*ti].clips.retain(|c| c.id != *cid);
            if !touched.contains(ti) {
                touched.push(*ti);
            }
        }
        self.cleanup_singleton_groups();
        for t in touched {
            self.apply_overlap_crossfades_on_track(t);
        }
        valid.len()
    }

    /// Delete a clip — if it belongs to a Clip Group, deletes ALL clips in that group in 1 Undo step!
    pub fn delete_clip_or_group(&mut self, track_idx: usize, clip_id: u64) -> usize {
        if let Some(gid) = self.clip_group_id(track_idx, clip_id) {
            let members = self.clips_in_group(gid);
            self.delete_clips_list(&members)
        } else {
            self.delete_clips_list(&[(track_idx, clip_id)])
        }
    }

    /// Duplicate one or more clips in-place without pushing Undo (caller pushes Undo before calling).
    /// Used by `Alt/Option + Drag` to clone and immediately drag the clone(s).
    /// Returns `(track_idx, new_clip_id, timeline_start)` in matching order.
    pub fn duplicate_clips_in_place_no_undo(
        &mut self,
        targets: &[(usize, u64)],
        preserve_as_new_group: bool,
    ) -> Vec<(usize, u64, u64)> {
        let new_gid = if preserve_as_new_group && targets.len() >= 2 {
            Some(self.alloc_id())
        } else {
            None
        };
        let mut out = Vec::with_capacity(targets.len());
        let mut touched = Vec::new();
        for &(ti, cid) in targets {
            if ti >= self.tracks.len() {
                continue;
            }
            let Some(orig) = self.tracks[ti].clips.iter().find(|c| c.id == cid).cloned() else {
                continue;
            };
            let new_id = self.alloc_id();
            let mut copy = orig;
            copy.id = new_id;
            copy.group_id = new_gid;
            copy.auto_fade_in = false;
            copy.auto_fade_out = false;
            let start = copy.timeline_start;
            self.tracks[ti].clips.push(copy);
            if !touched.contains(&ti) {
                touched.push(ti);
            }
            out.push((ti, new_id, start));
        }
        for t in touched {
            self.tracks[t].sort_clips();
        }
        out
    }

    /// Toggle non-destructive mute on one or more clips (automatically expands to full Clip Groups).
    /// If at least one target clip is unmuted, mutes all; if all are muted, unmutes all.
    /// Returns `Some(new_muted_state)` if any clip was toggled.
    pub fn toggle_mute_clips(&mut self, targets: &[(usize, u64)]) -> Option<bool> {
        let mut expanded: Vec<(usize, u64)> = Vec::new();
        for &(ti, cid) in targets {
            if ti >= self.tracks.len() {
                continue;
            }
            if !self.tracks[ti].clips.iter().any(|c| c.id == cid) {
                continue;
            }
            if let Some(gid) = self.clip_group_id(ti, cid) {
                for m in self.clips_in_group(gid) {
                    if !expanded.contains(&m) {
                        expanded.push(m);
                    }
                }
            } else if !expanded.contains(&(ti, cid)) {
                expanded.push((ti, cid));
            }
        }
        if expanded.is_empty() {
            return None;
        }
        let any_unmuted = expanded.iter().any(|&(ti, cid)| {
            self.tracks[ti]
                .clips
                .iter()
                .find(|c| c.id == cid)
                .map(|c| !c.muted)
                .unwrap_or(false)
        });
        self.push_undo();
        for (ti, cid) in expanded {
            if let Some(c) = self.tracks[ti].clips.iter_mut().find(|c| c.id == cid) {
                c.muted = any_unmuted;
            }
        }
        Some(any_unmuted)
    }

    /// Non-destructively trim/shrink/expand a clip's left edge (`timeline_start` + `source_offset`).
    /// Keeps `timeline_end()` anchored and clamps cleanly to `[0 .. source_len]`.
    pub fn trim_clip_start_no_undo(&mut self, track_idx: usize, clip_id: u64, new_start: u64) {
        if track_idx >= self.tracks.len() {
            return;
        }
        const MIN_CLIP_LEN: u64 = 64;
        if let Some(c) = self.tracks[track_idx].clips.iter_mut().find(|c| c.id == clip_id) {
            let orig_end = c.timeline_end();
            let earliest_by_source = c.timeline_start.saturating_sub(c.source_offset);
            let max_start = orig_end.saturating_sub(MIN_CLIP_LEN);
            let clamped_start = new_start.clamp(earliest_by_source, max_start);
            if clamped_start == c.timeline_start {
                return;
            }
            if clamped_start > c.timeline_start {
                let d = clamped_start - c.timeline_start;
                c.timeline_start = clamped_start;
                c.source_offset = c.source_offset.saturating_add(d);
                c.length = orig_end.saturating_sub(clamped_start);
            } else {
                let d = c.timeline_start - clamped_start;
                c.timeline_start = clamped_start;
                c.source_offset = c.source_offset.saturating_sub(d);
                c.length = orig_end.saturating_sub(clamped_start);
            }
            if c.fade_in_samples + c.fade_out_samples > c.length {
                c.fade_in_samples = c.fade_in_samples.min(c.length);
                c.fade_out_samples =
                    c.fade_out_samples.min(c.length.saturating_sub(c.fade_in_samples));
            }
        } else {
            return;
        }
        self.tracks[track_idx].sort_clips();
        self.apply_overlap_crossfades_on_track(track_idx);
    }

    /// Non-destructively trim/shrink/expand a clip's right edge (`length`).
    /// Keeps `timeline_start` anchored and clamps cleanly to `[MIN_CLIP_LEN .. source_len - source_offset]`.
    pub fn trim_clip_end_no_undo(&mut self, track_idx: usize, clip_id: u64, new_end: u64) {
        if track_idx >= self.tracks.len() {
            return;
        }
        const MIN_CLIP_LEN: u64 = 64;
        if let Some(c) = self.tracks[track_idx].clips.iter_mut().find(|c| c.id == clip_id) {
            let max_len = (c.source.len() as u64)
                .saturating_sub(c.source_offset)
                .max(MIN_CLIP_LEN);
            let min_end = c.timeline_start.saturating_add(MIN_CLIP_LEN);
            let max_end = c.timeline_start.saturating_add(max_len);
            let clamped_end = new_end.clamp(min_end, max_end);
            let new_len = clamped_end.saturating_sub(c.timeline_start);
            if new_len == c.length {
                return;
            }
            c.length = new_len;
            if c.fade_in_samples + c.fade_out_samples > c.length {
                c.fade_out_samples = c.fade_out_samples.min(c.length);
                c.fade_in_samples =
                    c.fade_in_samples.min(c.length.saturating_sub(c.fade_out_samples));
            }
        } else {
            return;
        }
        self.apply_overlap_crossfades_on_track(track_idx);
    }

    /// Export a clip's exact audio region played in REVERSE into the Clip List (`"<name>_REV"`).
    /// Returns `Some((clip_list_id, name))` on success.
    pub fn export_clip_reversed_to_clip_list(
        &mut self,
        track_idx: usize,
        clip_id: u64,
    ) -> Option<(u64, String)> {
        let clip = self
            .tracks
            .get(track_idx)?
            .clips
            .iter()
            .find(|c| c.id == clip_id)?
            .clone();
        let len = clip.length as usize;
        if len == 0 {
            return None;
        }
        let is_stereo = clip.source.right.is_some();
        let mut left = Vec::with_capacity(len);
        let mut right = if is_stereo {
            Some(Vec::with_capacity(len))
        } else {
            None
        };
        let off = clip.source_offset as usize;
        for rel in (0..len).rev() {
            let idx = off + rel;
            let (sl, sr) = clip.source.sample_lr(idx);
            left.push((sl * clip.gain_linear).clamp(-1.0, 1.0));
            if let Some(ref mut rv) = right {
                rv.push((sr * clip.gain_linear).clamp(-1.0, 1.0));
            }
        }
        let buf_id = self.alloc_id();
        let rev_name = format!("{}_REV", clip.name);
        let buf = Arc::new(AudioBuffer::new(
            buf_id,
            rev_name.clone(),
            self.sample_rate,
            left,
            right,
        ));
        let item_id = self.add_to_clip_list(buf, Some(rev_name.clone()), None);
        Some((item_id, rev_name))
    }

    /// LEFT MONO Override (`use_right = false`) or RIGHT MONO Override (`use_right = true`):
    /// Immediately replaces the clip's audio in-place (1 Undo step) with dual-mono copies of
    /// its Left or Right channel (`L -> L+R` or `R -> L+R`).
    pub fn override_clip_mono_in_place(
        &mut self,
        track_idx: usize,
        clip_id: u64,
        use_right: bool,
    ) -> bool {
        let Some(clip_pos) = self
            .tracks
            .get(track_idx)
            .and_then(|tr| tr.clips.iter().position(|c| c.id == clip_id))
        else {
            return false;
        };
        let clip = self.tracks[track_idx].clips[clip_pos].clone();
        let len = clip.length as usize;
        if len == 0 {
            return false;
        }
        let off = clip.source_offset as usize;
        let mut mono = Vec::with_capacity(len);
        for rel in 0..len {
            let idx = off + rel;
            let (sl, sr) = clip.source.sample_lr(idx);
            mono.push(if use_right { sr } else { sl });
        }
        self.push_undo();
        let buf_id = self.alloc_id();
        let tag = if use_right { "R-MONO" } else { "L-MONO" };
        let new_buf = Arc::new(AudioBuffer::new(
            buf_id,
            format!("{} [{}]", clip.name, tag),
            self.sample_rate,
            mono.clone(),
            Some(mono), // Dual-mono: two identical Left or two identical Right channels!
        ));
        let target = &mut self.tracks[track_idx].clips[clip_pos];
        target.source = new_buf;
        target.source_offset = 0;
        target.length = len as u64;
        true
    }

    /// Split `clip_id` on `track_idx` at `[sel_start, sel_end)` into Left / Middle / Right clips
    /// in a single Undo step so the selected segment immediately becomes an independent movable clip.
    /// Returns `Some((mid_clip_id, mid_start, mid_end))` if a split occurred.
    pub fn split_clip_by_selection(
        &mut self,
        track_idx: usize,
        clip_id: u64,
        sel_start: u64,
        sel_end: u64,
    ) -> Option<(u64, u64, u64)> {
        if track_idx >= self.tracks.len() {
            return None;
        }
        let pos_idx = self.tracks[track_idx]
            .clips
            .iter()
            .position(|c| c.id == clip_id)?;
        let orig = self.tracks[track_idx].clips[pos_idx].clone();
        let orig_start = orig.timeline_start;
        let orig_end = orig.timeline_end();

        let mid_start = sel_start.max(orig_start);
        let mid_end = sel_end.min(orig_end);
        if mid_end <= mid_start {
            return None;
        }
        // Selection already covers the entire clip — no split needed
        if mid_start == orig_start && mid_end == orig_end {
            return None;
        }

        self.push_undo();
        self.tracks[track_idx].clips.remove(pos_idx);

        // 1) Left remnant clip [orig_start .. mid_start)
        if mid_start > orig_start {
            let left_len = mid_start - orig_start;
            let mut left_clip = orig.clone();
            left_clip.id = self.alloc_id();
            left_clip.length = left_len;
            left_clip.fade_in_samples = orig.fade_in_samples.min(left_len);
            left_clip.fade_out_samples = 0;
            left_clip.fade_out_curve = 0.0;
            self.tracks[track_idx].clips.push(left_clip);
        }

        // 2) Isolated Middle clip [mid_start .. mid_end)
        let mid_len = mid_end - mid_start;
        let mid_id = self.alloc_id();
        let mid_clip = TrackClip {
            id: mid_id,
            name: orig.name.clone(),
            source: orig.source.clone(),
            timeline_start: mid_start,
            source_offset: orig.source_offset + (mid_start - orig_start),
            length: mid_len,
            gain_linear: orig.gain_linear,
            fade_in_samples: if mid_start == orig_start {
                orig.fade_in_samples.min(mid_len)
            } else {
                0
            },
            fade_out_samples: if mid_end == orig_end {
                orig.fade_out_samples.min(mid_len)
            } else {
                0
            },
            fade_in_curve: if mid_start == orig_start {
                orig.fade_in_curve
            } else {
                0.0
            },
            fade_out_curve: if mid_end == orig_end {
                orig.fade_out_curve
            } else {
                0.0
            },
            auto_fade_in: false,
            auto_fade_out: false,
            group_id: None,
            muted: orig.muted,
            fx: orig.fx,
        };
        self.tracks[track_idx].clips.push(mid_clip);

        // 3) Right remnant clip [mid_end .. orig_end)
        if mid_end < orig_end {
            let right_len = orig_end - mid_end;
            let right_clip = TrackClip {
                id: self.alloc_id(),
                name: orig.name.clone(),
                source: orig.source.clone(),
                timeline_start: mid_end,
                source_offset: orig.source_offset + (mid_end - orig_start),
                length: right_len,
                gain_linear: orig.gain_linear,
                fade_in_samples: 0,
                fade_out_samples: orig.fade_out_samples.min(right_len),
                fade_in_curve: 0.0,
                fade_out_curve: orig.fade_out_curve,
                auto_fade_in: false,
                auto_fade_out: orig.auto_fade_out,
                group_id: orig.group_id,
                muted: orig.muted,
                fx: orig.fx,
            };
            self.tracks[track_idx].clips.push(right_clip);
        }

        self.tracks[track_idx].sort_clips();
        Some((mid_id, mid_start, mid_end))
    }

    /// Split all clips crossing `self.playhead` on active selected tracks (plus any synchronized
    /// Clip Group members crossing `self.playhead`) in a single Undo step (`S` shortcut).
    /// Returns the number of clips split.
    pub fn split_clips_at_playhead(&mut self) -> usize {
        let pos = self.playhead;
        let sel_tracks = self.active_selected_tracks();

        let mut targets: Vec<(usize, u64)> = Vec::new();
        let mut hit_groups: Vec<u64> = Vec::new();
        for &ti in &sel_tracks {
            if ti >= self.tracks.len() {
                continue;
            }
            for c in &self.tracks[ti].clips {
                if c.timeline_start < pos && pos < c.timeline_end() {
                    let key = (ti, c.id);
                    if !targets.contains(&key) {
                        targets.push(key);
                    }
                    if let Some(gid) = c.group_id {
                        if !hit_groups.contains(&gid) {
                            hit_groups.push(gid);
                        }
                    }
                }
            }
        }

        // Also split any other members of affected Clip Groups crossing the Playhead
        for gid in hit_groups {
            for (ti, cid) in self.clips_in_group(gid) {
                if let Some(c) = self.tracks[ti].clips.iter().find(|c| c.id == cid) {
                    if c.timeline_start < pos && pos < c.timeline_end() && !targets.contains(&(ti, cid)) {
                        targets.push((ti, cid));
                    }
                }
            }
        }

        if targets.is_empty() {
            return 0;
        }

        // Count how many clips per Clip Group are being split so right halves stay grouped if >= 2
        let mut group_split_counts: HashMap<u64, usize> = HashMap::new();
        for &(ti, cid) in &targets {
            if let Some(gid) = self.clip_group_id(ti, cid) {
                *group_split_counts.entry(gid).or_insert(0) += 1;
            }
        }

        self.push_undo();
        let mut right_group_ids: HashMap<u64, u64> = HashMap::new();
        for (&gid, &cnt) in &group_split_counts {
            if cnt >= 2 {
                right_group_ids.insert(gid, self.alloc_id());
            }
        }

        let mut touched_tracks: Vec<usize> = Vec::new();
        let mut split_count = 0usize;

        for (ti, cid) in targets {
            let Some(idx) = self.tracks[ti].clips.iter().position(|c| c.id == cid) else {
                continue;
            };
            let orig = self.tracks[ti].clips.remove(idx);
            let orig_start = orig.timeline_start;
            let orig_end = orig.timeline_end();
            if pos <= orig_start || pos >= orig_end {
                self.tracks[ti].clips.push(orig);
                continue;
            }
            let left_len = pos - orig_start;
            let right_len = orig_end - pos;

            let mut left_clip = orig.clone();
            left_clip.length = left_len;
            left_clip.fade_in_samples = orig.fade_in_samples.min(left_len);
            left_clip.fade_out_samples = 0;
            left_clip.fade_out_curve = 0.0;
            left_clip.auto_fade_out = false;

            let right_gid = orig
                .group_id
                .and_then(|gid| right_group_ids.get(&gid).copied());
            let right_clip = TrackClip {
                id: self.alloc_id(),
                name: orig.name.clone(),
                source: orig.source.clone(),
                timeline_start: pos,
                source_offset: orig.source_offset + left_len,
                length: right_len,
                gain_linear: orig.gain_linear,
                fade_in_samples: 0,
                fade_out_samples: orig.fade_out_samples.min(right_len),
                fade_in_curve: 0.0,
                fade_out_curve: orig.fade_out_curve,
                auto_fade_in: false,
                auto_fade_out: orig.auto_fade_out,
                group_id: right_gid,
                muted: orig.muted,
                fx: orig.fx,
            };

            self.tracks[ti].clips.push(left_clip);
            self.tracks[ti].clips.push(right_clip);
            if !touched_tracks.contains(&ti) {
                touched_tracks.push(ti);
            }
            split_count += 1;
        }

        self.cleanup_singleton_groups();
        for t in touched_tracks {
            self.tracks[t].sort_clips();
            self.apply_overlap_crossfades_on_track(t);
        }
        split_count
    }

    // -------------------------------------------------------------------------
    // Project Persistence (parent folder `projekat/` containing `projekat.obae` + `media/`)
    // -------------------------------------------------------------------------

    /// Save the project as `<projekat>/<projekat>.obae` with WAV assets in `<projekat>/media/`.
    /// Returns the resolved `.obae` project file path.
    pub fn save_project(&mut self, target_path: &Path) -> Result<PathBuf, String> {
        let is_proj_file = target_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("tdaw") || e.eq_ignore_ascii_case("obae"))
            .unwrap_or(false);
        let save_ext = target_path
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.eq_ignore_ascii_case("obae") || e.eq_ignore_ascii_case("tdaw"))
            .unwrap_or("tdaw")
            .to_lowercase();

        let (proj_dir, proj_file, name) = if is_proj_file {
            let stem = target_path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Project")
                .to_string();
            let parent = target_path.parent().unwrap_or_else(|| Path::new("."));
            let parent_matches_stem = parent
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case(&stem))
                .unwrap_or(false);
            let dir = if parent_matches_stem {
                parent.to_path_buf()
            } else {
                parent.join(&stem)
            };
            let file = dir.join(format!("{}.{}", stem, save_ext));
            (dir, file, stem)
        } else {
            let dir = target_path.to_path_buf();
            let stem = dir
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Project")
                .to_string();
            let file = dir.join(format!("{}.tdaw", stem));
            (dir, file, stem)
        };

        fs::create_dir_all(&proj_dir)
            .map_err(|e| format!("Cannot create project dir {}: {}", proj_dir.display(), e))?;
        let media_dir = proj_dir.join("media");
        fs::create_dir_all(&media_dir)
            .map_err(|e| format!("Cannot create media dir: {}", e))?;

        let mut saved_buffers: HashMap<u64, String> = HashMap::new();
        let mut save_buf = |buf: &AudioBuffer| -> Result<String, String> {
            if let Some(existing) = saved_buffers.get(&buf.id) {
                return Ok(existing.clone());
            }
            let filename = format!("audio_{}.wav", buf.id);
            let path = media_dir.join(&filename);
            if !path.exists() {
                media::export_wav(&path, buf, 24)?;
            }
            saved_buffers.insert(buf.id, filename.clone());
            Ok(filename)
        };

        let mut s_tracks = Vec::new();
        for t in &self.tracks {
            let mut s_clips = Vec::new();
            for c in &t.clips {
                let file = save_buf(&c.source)?;
                s_clips.push(SerClip {
                    id: c.id,
                    name: c.name.clone(),
                    buffer_id: c.source.id,
                    audio_file: file,
                    timeline_start: c.timeline_start,
                    source_offset: c.source_offset,
                    length: c.length,
                    gain_linear: c.gain_linear,
                    fade_in_samples: c.fade_in_samples,
                    fade_out_samples: c.fade_out_samples,
                    fade_in_curve: c.fade_in_curve,
                    fade_out_curve: c.fade_out_curve,
                    auto_fade_in: c.auto_fade_in,
                    auto_fade_out: c.auto_fade_out,
                    group_id: c.group_id,
                    muted: c.muted,
                    fx: c.fx,
                });
            }
            s_tracks.push(SerTrack {
                name: t.name.clone(),
                clips: s_clips,
                automation: t.automation.clone(),
                volume_db: t.volume_db,
                pan: t.pan,
                mute: t.mute,
                solo: t.solo,
                arm: t.arm,
                sync: t.sync,
                input_channel: t.input_channel,
                input_stereo: t.input_stereo,
                input_loopback: t.input_loopback,
                eq: t.eq,
                comp: t.comp,
                slm: t.slm,
                limiter: t.limiter,
                reverb: t.reverb,
                delay: t.delay,
                minimal_view: t.minimal_view,
            });
        }

        let mut s_clip_list = Vec::new();
        for item in &self.clip_list {
            let file = save_buf(&item.buffer)?;
            s_clip_list.push(SerClipListItem {
                id: item.id,
                name: item.name.clone(),
                buffer_id: item.buffer.id,
                audio_file: file,
            });
        }

        let doc = SerProject {
            name: name.clone(),
            sample_rate: self.sample_rate,
            tracks: s_tracks,
            markers: self.markers.clone(),
            clip_list: s_clip_list,
            playhead: self.playhead,
            sel_start: self.sel_start,
            sel_end: self.sel_end,
            audition_secs: self.audition_secs,
            micro_crossfade_ms: self.micro_crossfade_ms,
            auto_overlap_xfade: self.auto_overlap_xfade,
            record_mode: self.record_mode,
            master: self.master,
        };

        let json = serde_json::to_string_pretty(&doc)
            .map_err(|e| format!("Serialize error: {}", e))?;
        fs::write(&proj_file, json)
            .map_err(|e| format!("Write {} error: {}", proj_file.display(), e))?;

        self.name = name;
        self.project_dir = Some(proj_dir);
        self.project_file = Some(proj_file.clone());
        self.modified = false;
        Ok(proj_file)
    }

    /// Build a lightweight, thread-safe crash-recovery snapshot (only clones metadata + `Arc<AudioBuffer>` handles).
    /// Actual WAV + atomic JSON disk I/O runs off the UI thread via `RecoverySnapshot::write_to_dir`.
    pub fn build_recovery_snapshot(&self) -> RecoverySnapshot {
        let mut unique_buffers: Vec<(String, Arc<AudioBuffer>)> = Vec::new();
        let mut seen_ids: HashMap<u64, String> = HashMap::new();

        let mut register_buf = |buf: &Arc<AudioBuffer>| -> String {
            if let Some(existing) = seen_ids.get(&buf.id) {
                return existing.clone();
            }
            let filename = format!("audio_{}.wav", buf.id);
            seen_ids.insert(buf.id, filename.clone());
            unique_buffers.push((filename.clone(), buf.clone()));
            filename
        };

        let mut s_tracks = Vec::with_capacity(self.tracks.len());
        for t in &self.tracks {
            let mut s_clips = Vec::with_capacity(t.clips.len());
            for c in &t.clips {
                let file = register_buf(&c.source);
                s_clips.push(SerClip {
                    id: c.id,
                    name: c.name.clone(),
                    buffer_id: c.source.id,
                    audio_file: file,
                    timeline_start: c.timeline_start,
                    source_offset: c.source_offset,
                    length: c.length,
                    gain_linear: c.gain_linear,
                    fade_in_samples: c.fade_in_samples,
                    fade_out_samples: c.fade_out_samples,
                    fade_in_curve: c.fade_in_curve,
                    fade_out_curve: c.fade_out_curve,
                    auto_fade_in: c.auto_fade_in,
                    auto_fade_out: c.auto_fade_out,
                    group_id: c.group_id,
                    muted: c.muted,
                    fx: c.fx,
                });
            }
            s_tracks.push(SerTrack {
                name: t.name.clone(),
                clips: s_clips,
                automation: t.automation.clone(),
                volume_db: t.volume_db,
                pan: t.pan,
                mute: t.mute,
                solo: t.solo,
                arm: t.arm,
                sync: t.sync,
                input_channel: t.input_channel,
                input_stereo: t.input_stereo,
                input_loopback: t.input_loopback,
                eq: t.eq,
                comp: t.comp,
                slm: t.slm,
                limiter: t.limiter,
                reverb: t.reverb,
                delay: t.delay,
                minimal_view: t.minimal_view,
            });
        }

        let mut s_clip_list = Vec::with_capacity(self.clip_list.len());
        for item in &self.clip_list {
            let file = register_buf(&item.buffer);
            s_clip_list.push(SerClipListItem {
                id: item.id,
                name: item.name.clone(),
                buffer_id: item.buffer.id,
                audio_file: file,
            });
        }

        let doc = SerProject {
            name: self.name.clone(),
            sample_rate: self.sample_rate,
            tracks: s_tracks,
            markers: self.markers.clone(),
            clip_list: s_clip_list,
            playhead: self.playhead,
            sel_start: self.sel_start,
            sel_end: self.sel_end,
            audition_secs: self.audition_secs,
            micro_crossfade_ms: self.micro_crossfade_ms,
            auto_overlap_xfade: self.auto_overlap_xfade,
            record_mode: self.record_mode,
            master: self.master,
        };

        RecoverySnapshot {
            doc,
            buffers: unique_buffers,
        }
    }

    /// Inspect a recovery autosave directory and extract all recoverable audio files
    /// as `(display_name, AudioBuffer)` pairs for the "Restore Audio to Clip List" option.
    pub fn load_recovery_audio_buffers(
        autosave_dir: &Path,
        target_sr: u32,
        alloc_start_id: u64,
    ) -> Vec<(String, Arc<AudioBuffer>)> {
        let mut results: Vec<(String, Arc<AudioBuffer>)> = Vec::new();
        let mut next_id = alloc_start_id;
        let media_dir = autosave_dir.join("media");
        let json_path = autosave_dir.join("autosave.tdaw");

        // Map `audio_<id>.wav` -> friendly clip/item name from `autosave.tdaw` if readable
        let mut friendly_names: HashMap<String, String> = HashMap::new();
        if let Ok(text) = fs::read_to_string(&json_path) {
            if let Ok(doc) = serde_json::from_str::<SerProject>(&text) {
                for tr in &doc.tracks {
                    for c in &tr.clips {
                        friendly_names
                            .entry(c.audio_file.clone())
                            .or_insert_with(|| c.name.clone());
                    }
                }
                for it in &doc.clip_list {
                    friendly_names
                        .entry(it.audio_file.clone())
                        .or_insert_with(|| it.name.clone());
                }
            }
        }

        if let Ok(rd) = fs::read_dir(&media_dir) {
            let mut wav_paths: Vec<PathBuf> = rd
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|x| x.to_str())
                            .map(|x| x.eq_ignore_ascii_case("wav"))
                            .unwrap_or(false)
                })
                .collect();
            wav_paths.sort();

            for path in wav_paths {
                let fname = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Recovered")
                    .to_string();
                let label = friendly_names.get(&fname).cloned().unwrap_or_else(|| {
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Recovered")
                        .to_string()
                });
                if let Ok(mut buf) = media::load_audio_file(&path, next_id, target_sr) {
                    if !buf.is_empty() {
                        buf.name = label.clone();
                        results.push((label, Arc::new(buf)));
                        next_id += 1;
                    }
                }
            }
        }
        results
    }

    /// Quick metadata peek for displaying the Crash Recovery modal without loading audio waveforms yet.
    pub fn peek_recovery_info(autosave_dir: &Path) -> Option<(String, usize)> {
        let json_path = autosave_dir.join("autosave.tdaw");
        let text = fs::read_to_string(&json_path).ok()?;
        let doc: SerProject = serde_json::from_str(&text).ok()?;
        let mut unique_files: Vec<String> = Vec::new();
        for tr in &doc.tracks {
            for c in &tr.clips {
                if !unique_files.contains(&c.audio_file) {
                    unique_files.push(c.audio_file.clone());
                }
            }
        }
        for it in &doc.clip_list {
            if !unique_files.contains(&it.audio_file) {
                unique_files.push(it.audio_file.clone());
            }
        }
        Some((doc.name, unique_files.len()))
    }

    /// Load a project from either a `.tdaw` / `.obae` (or legacy `project.json`) file OR a project folder.
    pub fn load_project(path: &Path) -> Result<Self, String> {
        let (proj_dir, json_path) = if path.is_file() {
            let dir = path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            (dir, path.to_path_buf())
        } else {
            let dir = path.to_path_buf();
            let stem_tdaw = dir
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| dir.join(format!("{}.tdaw", s)));
            let stem_obae = dir
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| dir.join(format!("{}.obae", s)));
            let found_file = stem_tdaw
                .filter(|p| p.is_file())
                .or_else(|| stem_obae.filter(|p| p.is_file()))
                .or_else(|| {
                    fs::read_dir(&dir).ok().and_then(|rd| {
                        rd.filter_map(|e| e.ok())
                            .map(|e| e.path())
                            .find(|p| {
                                p.is_file()
                                    && p.extension()
                                        .and_then(|x| x.to_str())
                                        .map(|x| {
                                            x.eq_ignore_ascii_case("tdaw")
                                                || x.eq_ignore_ascii_case("obae")
                                        })
                                        .unwrap_or(false)
                            })
                    })
                })
                .unwrap_or_else(|| dir.join("project.json"));
            (dir, found_file)
        };

        let text = fs::read_to_string(&json_path)
            .map_err(|e| format!("Cannot read {}: {}", json_path.display(), e))?;
        let doc: SerProject = serde_json::from_str(&text)
            .map_err(|e| format!("Invalid project file {}: {}", json_path.display(), e))?;

        let media_dir = proj_dir.join("media");
        let mut loaded_buffers: HashMap<u64, Arc<AudioBuffer>> = HashMap::new();
        let mut max_id = 1_u64;

        let mut load_buf = |buf_id: u64, filename: &str| -> Result<Arc<AudioBuffer>, String> {
            if let Some(b) = loaded_buffers.get(&buf_id) {
                return Ok(b.clone());
            }
            let buf = Arc::new(media::load_audio_file(
                &media_dir.join(filename),
                buf_id,
                doc.sample_rate,
            )?);
            loaded_buffers.insert(buf_id, buf.clone());
            Ok(buf)
        };

        let mut proj = Project::new(doc.sample_rate);
        proj.name = doc.name;
        proj.project_dir = Some(proj_dir);
        proj.project_file = Some(json_path);
        proj.playhead = doc.playhead;
        proj.sel_start = doc.sel_start;
        proj.sel_end = doc.sel_end;
        proj.audition_secs = doc.audition_secs;
        proj.micro_crossfade_ms = doc.micro_crossfade_ms;
        proj.auto_overlap_xfade = doc.auto_overlap_xfade;
        proj.record_mode = doc.record_mode;
        proj.master = doc.master;
        proj.markers = doc.markers;
        for m in &proj.markers {
            max_id = max_id.max(m.id + 1);
        }

        proj.tracks.clear();
        for (i, st) in doc.tracks.into_iter().take(MAX_TRACKS).enumerate() {
            let mut tr = Track::new(i);
            tr.name = st.name;
            tr.automation = st.automation;
            tr.volume_db = st.volume_db;
            tr.pan = st.pan.clamp(-1.0, 1.0);
            tr.mute = st.mute;
            tr.solo = st.solo;
            tr.arm = st.arm;
            tr.sync = st.sync;
            tr.input_channel = st.input_channel;
            tr.input_loopback = st.input_loopback;
            tr.input_stereo = if st.input_loopback { true } else { st.input_stereo };
            tr.eq = st.eq;
            tr.comp = st.comp;
            tr.slm = st.slm;
            tr.limiter = st.limiter;
            tr.reverb = st.reverb;
            tr.delay = st.delay;
            tr.minimal_view = st.minimal_view;
            for sc in st.clips {
                max_id = max_id.max(sc.id + 1).max(sc.buffer_id + 1);
                let src = load_buf(sc.buffer_id, &sc.audio_file)?;
                if let Some(gid) = sc.group_id {
                    max_id = max_id.max(gid + 1);
                }
                tr.clips.push(TrackClip {
                    id: sc.id,
                    name: sc.name,
                    source: src,
                    timeline_start: sc.timeline_start,
                    source_offset: sc.source_offset,
                    length: sc.length,
                    gain_linear: sc.gain_linear,
                    fade_in_samples: sc.fade_in_samples,
                    fade_out_samples: sc.fade_out_samples,
                    fade_in_curve: sc.fade_in_curve.clamp(-1.0, 1.0),
                    fade_out_curve: sc.fade_out_curve.clamp(-1.0, 1.0),
                    auto_fade_in: sc.auto_fade_in,
                    auto_fade_out: sc.auto_fade_out,
                    group_id: sc.group_id,
                    muted: sc.muted,
                    fx: sc.fx,
                });
            }
            tr.sort_clips();
            proj.tracks.push(tr);
        }
        if proj.tracks.is_empty() {
            proj.tracks = (0..DEFAULT_TRACKS).map(Track::new).collect();
        }

        for item in doc.clip_list {
            max_id = max_id.max(item.id + 1).max(item.buffer_id + 1);
            let buf = load_buf(item.buffer_id, &item.audio_file)?;
            proj.clip_list.push(ClipListItem {
                id: item.id,
                name: item.name,
                buffer: buf,
                source_path: None,
            });
        }

        proj.next_id = max_id;
        proj.modified = false;
        Ok(proj)
    }
}

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize)]
struct SerProject {
    name: String,
    sample_rate: u32,
    tracks: Vec<SerTrack>,
    markers: Vec<Marker>,
    clip_list: Vec<SerClipListItem>,
    playhead: u64,
    sel_start: u64,
    sel_end: u64,
    audition_secs: f32,
    micro_crossfade_ms: f32,
    #[serde(default = "default_true")]
    auto_overlap_xfade: bool,
    record_mode: RecordMode,
    #[serde(default)]
    master: MasterBusSettings,
}

#[derive(Serialize, Deserialize)]
struct SerTrack {
    name: String,
    clips: Vec<SerClip>,
    automation: AutomationCurve,
    volume_db: f32,
    #[serde(default)]
    pan: f32,
    mute: bool,
    solo: bool,
    arm: bool,
    sync: bool,
    #[serde(default)]
    input_channel: usize,
    #[serde(default)]
    input_stereo: bool,
    #[serde(default)]
    input_loopback: bool,
    #[serde(default)]
    eq: TrackEqSettings,
    #[serde(default)]
    comp: TrackCompSettings,
    #[serde(default)]
    slm: TrackSoftLimiterSettings,
    #[serde(default)]
    limiter: MasterLimiterSettings,
    #[serde(default)]
    reverb: TrackReverbSettings,
    #[serde(default)]
    delay: TrackDelaySettings,
    #[serde(default)]
    minimal_view: bool,
}

#[derive(Serialize, Deserialize)]
struct SerClip {
    id: u64,
    name: String,
    buffer_id: u64,
    audio_file: String,
    timeline_start: u64,
    source_offset: u64,
    length: u64,
    gain_linear: f32,
    fade_in_samples: u64,
    fade_out_samples: u64,
    #[serde(default)]
    fade_in_curve: f32,
    #[serde(default)]
    fade_out_curve: f32,
    #[serde(default)]
    auto_fade_in: bool,
    #[serde(default)]
    auto_fade_out: bool,
    #[serde(default)]
    group_id: Option<u64>,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    fx: ClipFxSettings,
}

#[derive(Serialize, Deserialize)]
struct SerClipListItem {
    id: u64,
    name: String,
    buffer_id: u64,
    audio_file: String,
}

/// Thread-safe, atomic crash-recovery snapshot payload written off the UI thread.
pub struct RecoverySnapshot {
    doc: SerProject,
    buffers: Vec<(String, Arc<AudioBuffer>)>,
}

impl RecoverySnapshot {
    /// Persist missing WAV assets (skipping already-saved buffers for <1ms incremental autosaves!)
    /// and atomically update `autosave.tdaw` via write-temp + rename so a crash mid-write never corrupts it.
    pub fn write_to_dir(&self, autosave_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(autosave_dir)
            .map_err(|e| format!("Cannot create recovery dir: {}", e))?;
        let media_dir = autosave_dir.join("media");
        fs::create_dir_all(&media_dir)
            .map_err(|e| format!("Cannot create recovery media dir: {}", e))?;

        for (filename, buf) in &self.buffers {
            let wav_path = media_dir.join(filename);
            if !wav_path.exists() {
                let tmp_wav = media_dir.join(format!("{}.tmp", filename));
                media::export_wav(&tmp_wav, buf, 24)?;
                fs::rename(&tmp_wav, &wav_path)
                    .map_err(|e| format!("Cannot finalize recovery wav: {}", e))?;
            }
        }

        let json = serde_json::to_string(&self.doc)
            .map_err(|e| format!("Recovery serialize error: {}", e))?;
        let tmp_json = autosave_dir.join("autosave.tdaw.tmp");
        let final_json = autosave_dir.join("autosave.tdaw");
        fs::write(&tmp_json, json)
            .map_err(|e| format!("Cannot write recovery snapshot: {}", e))?;
        fs::rename(&tmp_json, &final_json)
            .map_err(|e| format!("Cannot commit recovery snapshot: {}", e))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{format_timecode_parts, parse_timecode, PeakPyramid};

    fn make_tone(id: u64, sr: u32, secs: f32, amp: f32) -> Arc<AudioBuffer> {
        let len = (sr as f32 * secs) as usize;
        let mut left = Vec::with_capacity(len);
        for i in 0..len {
            let t = i as f32 / sr as f32;
            left.push((t * 440.0 * std::f32::consts::TAU).sin() * amp);
        }
        Arc::new(AudioBuffer::new(id, format!("Tone{}", id), sr, left, None))
    }

    #[test]
    fn test_timecode_hhmmss_hundredths() {
        let (hms, cs) = format_timecode_parts(48000 * 3661 + 480 * 45, 48000);
        assert_eq!(hms, "01:01:01");
        assert_eq!(cs, ".45");
        assert_eq!(parse_timecode("01:01:01.45", 48000), Some(48000 * 3661 + 480 * 45));
    }

    #[test]
    fn test_peak_pyramid_zero_smoothing_preserves_single_sample_spike() {
        let mut left = vec![0.0_f32; 48000];
        left[12345] = 0.95; // Single-sample click/breath transient
        left[20000] = -0.82;
        let pyr = PeakPyramid::build(&left, None);
        let pk = pyr.query_range(&left, None, 10000, 15000);
        assert!((pk.max - 0.95).abs() < 1e-5, "Single-sample spike must not be smoothed!");
        let pk2 = pyr.query_range(&left, None, 18000, 22000);
        assert!((pk2.min - (-0.82)).abs() < 1e-5);
    }

    #[test]
    fn test_ripple_delete_with_micro_crossfade_and_undo() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let buf = make_tone(1, sr, 4.0, 0.5);
        proj.insert_buffer_on_track(0, 0, buf, "Voice".to_string());
        assert_eq!(proj.tracks[0].end_sample(), sr as u64 * 4);

        // Select [1.0s .. 2.0s] and Ripple Delete
        proj.sel_start = sr as u64;
        proj.sel_end = sr as u64 * 2;
        assert!(proj.ripple_delete_selection());

        // Total duration shrunk by 1.0s
        assert_eq!(proj.tracks[0].end_sample(), sr as u64 * 3);
        // Splice clips have automatic micro-crossfade enabled!
        assert_eq!(proj.tracks[0].clips.len(), 2);
        assert!(proj.tracks[0].clips[0].fade_out_samples > 0);
        assert!(proj.tracks[0].clips[1].fade_in_samples > 0);

        // Undo restores exact 4.0s clip
        assert!(proj.undo());
        assert_eq!(proj.tracks[0].end_sample(), sr as u64 * 4);
    }

    #[test]
    fn test_erase_leaves_silence_without_shifting() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let buf = make_tone(1, sr, 4.0, 0.5);
        proj.insert_buffer_on_track(0, 0, buf, "Voice".to_string());

        proj.sel_start = sr as u64;
        proj.sel_end = sr as u64 * 2;
        assert!(proj.erase_selection());

        // End stays at 4.0s, gap between 1.0s and 2.0s
        assert_eq!(proj.tracks[0].end_sample(), sr as u64 * 4);
        assert_eq!(proj.tracks[0].clips.len(), 2);
        assert_eq!(proj.tracks[0].clips[0].timeline_end(), sr as u64);
        assert_eq!(proj.tracks[0].clips[1].timeline_start, sr as u64 * 2);
    }

    #[test]
    fn test_insert_silence_and_sync_tracks() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let b1 = make_tone(1, sr, 2.0, 0.5);
        let b2 = make_tone(2, sr, 1.0, 0.5);
        proj.insert_buffer_on_track(0, 0, b1, "Speech".to_string());
        proj.insert_buffer_on_track(1, sr as u64, b2, "Music".to_string());
        proj.tracks[0].sync = true;
        proj.tracks[1].sync = true;

        proj.focused_track = 0;
        proj.playhead = sr as u64 / 2; // 0.5s
        proj.insert_silence(1.0);

        // Track 1 split & pushed right by 1.0s -> total 3.0s
        assert_eq!(proj.tracks[0].end_sample(), sr as u64 * 3);
        // Track 2 synced clip starting at 1.0s (>= 0.5s) moved to 2.0s!
        assert_eq!(proj.tracks[1].clips[0].timeline_start, sr as u64 * 2);
    }

    #[test]
    fn test_protools_4point_selection_gain_and_fades() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        proj.sel_start = sr as u64;
        proj.sel_end = sr as u64 * 2;

        // +1 dB three times -> +3 dB inside plateau, 0 dB outside!
        assert!(proj.nudge_selection_db(1.0));
        assert!(proj.nudge_selection_db(1.0));
        assert!(proj.nudge_selection_db(1.0));
        let auto = &proj.tracks[0].automation;
        assert!((auto.db_at(sr as u64 / 2) - 0.0).abs() < 0.05);
        assert!((auto.db_at(sr as u64 + sr as u64 / 2) - 3.0).abs() < 0.05);
        assert!((auto.db_at(sr as u64 * 3) - 0.0).abs() < 0.05);

        // Fade In (I) & Fade Out (O)
        assert!(proj.fade_in_selection());
        assert!(proj.tracks[0].automation.db_at(sr as u64) <= -59.0);
        assert!(proj.fade_out_selection());
        assert!(proj.tracks[0].automation.db_at(sr as u64 * 2) <= -59.0);
    }

    #[test]
    fn test_normalize_and_clip_list_copy_and_inverted() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let buf = make_tone(1, sr, 3.0, 0.25); // ~-12 dBFS
        proj.insert_buffer_on_track(0, 0, buf, "Quiet".to_string());

        // Normalize whole track to -3.0 dBFS (~0.708)
        assert!(proj.normalize_selection(-3.0));
        let norm_render = proj.render_track_range(0, 0, sr as u64 * 3, true, "chk");
        let peak = norm_render.left.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!((peak - db_to_linear(-3.0)).abs() < 0.02);

        // Copy selection [1s..2s] and inverted selection to Clip List
        proj.sel_start = sr as u64;
        proj.sel_end = sr as u64 * 2;
        let c1 = proj.copy_selection_to_clip_list().unwrap();
        let c2 = proj.copy_inverted_selection_to_clip_list().unwrap();
        let item1 = proj.clip_list.iter().find(|c| c.id == c1).unwrap();
        let item2 = proj.clip_list.iter().find(|c| c.id == c2).unwrap();
        assert_eq!(item1.buffer.len(), sr as u64);
        assert_eq!(item2.buffer.len(), sr as u64 * 2);
    }

    #[test]
    fn test_markers_and_record_modes() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        proj.add_marker(sr as u64 * 2, Some("Punch".into()));
        proj.add_marker(sr as u64 * 5, Some("End".into()));

        assert_eq!(proj.next_marker_for_punch_in(sr as u64), Some(sr as u64 * 2));
        assert_eq!(proj.next_marker(sr as u64 * 2), Some(sr as u64 * 5));
        assert_eq!(proj.prev_marker(sr as u64 * 5), Some(sr as u64 * 2));

        // Record Insert vs Overwrite
        let orig = make_tone(1, sr, 4.0, 0.4);
        proj.insert_buffer_on_track(0, 0, orig, "Orig".into());
        let rec = make_tone(2, sr, 1.0, 0.8);
        proj.commit_recording(0, sr as u64 * 2, rec.clone(), RecordMode::Insert);
        assert_eq!(proj.tracks[0].end_sample(), sr as u64 * 5);

        proj.undo();
        proj.commit_recording(0, sr as u64 * 2, rec, RecordMode::Overwrite);
        assert_eq!(proj.tracks[0].end_sample(), sr as u64 * 4);
    }

    #[test]
    fn test_multi_track_simultaneous_record_and_single_undo() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let t1_mono = make_tone(10, sr, 1.5, 0.5);
        let len = (sr as f32 * 1.5) as usize;
        let t2_stereo = Arc::new(AudioBuffer::new(
            11,
            "StereoTake".into(),
            sr,
            vec![0.4; len],
            Some(vec![-0.4; len]),
        ));

        proj.commit_multi_recording(
            &[(0, sr as u64, t1_mono), (1, sr as u64, t2_stereo)],
            RecordMode::Overwrite,
        );
        assert_eq!(proj.tracks[0].clips.len(), 1);
        assert_eq!(proj.tracks[1].clips.len(), 1);
        assert!(!proj.tracks[0].clips[0].source.is_stereo());
        assert!(proj.tracks[1].clips[0].source.is_stereo());

        // Single Undo removes BOTH simultaneously recorded clips!
        assert!(proj.undo());
        assert!(proj.tracks[0].clips.is_empty());
        assert!(proj.tracks[1].clips.is_empty());
    }

    #[test]
    fn test_dynamic_tracks_default_2_max_16() {
        let mut proj = Project::new(48000);
        assert_eq!(proj.track_count(), 2);

        // Add up to 16 tracks + Stereo Out
        for _ in 2..16 {
            assert!(proj.add_track());
        }
        assert!(!proj.add_track()); // capped at 16
        assert_eq!(proj.track_count(), 16);

        // Remove & Undo
        assert!(proj.remove_track(15));
        assert_eq!(proj.track_count(), 15);
        assert!(proj.undo());
        assert_eq!(proj.track_count(), 16);
    }

    #[test]
    fn test_track_reverb_short_long_and_delay_dsp() {
        use crate::dsp::{ReverbType, TrackDelaySettings, TrackReverbSettings};

        let sr = 48000;
        let mut dsp = TrackChannelDsp::new(sr);
        let eq = TrackEqSettings::default();
        let comp = TrackCompSettings::default();
        let slm = TrackSoftLimiterSettings::default();

        // 1) Delay at 100ms (4800 samples), 50% wet -> impulse at sample 0 produces clear echo at ~4800
        let dly = TrackDelaySettings {
            enabled: true,
            mix: 0.5,
            time_ms: 100.0,
        };
        let rvb_off = TrackReverbSettings::default();
        let mut echo_peak = 0.0_f32;
        for i in 0..8000 {
            let inp = if i == 0 { 1.0 } else { 0.0 };
            let (ol, or) = dsp.process_sample_full(inp, inp, eq, comp, slm, dly, rvb_off);
            if i > 4000 {
                echo_peak = echo_peak.max(ol.abs()).max(or.abs());
            }
        }
        assert!(echo_peak > 0.2, "Expected clear delayed echo, got {}", echo_peak);

        // 2) Reverb Short vs Long produces smooth stereo tail with Long decaying longer than Short
        dsp.reset();
        let rvb_short = TrackReverbSettings {
            enabled: true,
            reverb_type: ReverbType::Short,
            mix: 1.0,
            reverb_time_secs: 0.6,
        };
        let mut tail_short = 0.0_f32;
        for i in 0..24000 {
            let inp = if i < 64 { 0.5 } else { 0.0 };
            let (ol, or) = dsp.process_sample_full(
                inp,
                inp,
                eq,
                comp,
                slm,
                TrackDelaySettings::default(),
                rvb_short,
            );
            if i > 18000 {
                tail_short += ol.abs() + or.abs();
            }
        }

        dsp.reset();
        let rvb_long = TrackReverbSettings {
            enabled: true,
            reverb_type: ReverbType::Long,
            mix: 1.0,
            reverb_time_secs: 3.5,
        };
        let mut tail_long = 0.0_f32;
        for i in 0..24000 {
            let inp = if i < 64 { 0.5 } else { 0.0 };
            let (ol, or) = dsp.process_sample_full(
                inp,
                inp,
                eq,
                comp,
                slm,
                TrackDelaySettings::default(),
                rvb_long,
            );
            if i > 18000 {
                tail_long += ol.abs() + or.abs();
            }
        }
        assert!(tail_short > 0.01, "Short reverb should produce audible tail");
        assert!(
            tail_long > tail_short * 2.0,
            "Long reverb (3.5s) tail ({}) should be clearly stronger than Short (0.6s) ({})",
            tail_long,
            tail_short
        );
    }

    #[test]
    fn test_export_options_default_wav_48k_24bit_and_formats() {
        let def = media::ExportOptions::default();
        assert_eq!(def.format, media::ExportFormat::Wav);
        assert_eq!(def.sample_rate, 48000);
        assert_eq!(def.wav_bit_depth, media::WavBitDepth::Int24);

        let sr = 48000;
        let buf = make_tone(50, sr, 0.3, 0.5);
        let tmp = std::env::temp_dir().join("qep_export_opts_test");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1) Default WAV 48k/24-bit
        let p_wav24 = tmp.join("bcast_48k_24b.wav");
        media::export_audio(&p_wav24, &buf, &def).expect("export wav 48k/24b");
        let r24 = hound::WavReader::open(&p_wav24).unwrap();
        assert_eq!(r24.spec().sample_rate, 48000);
        assert_eq!(r24.spec().bits_per_sample, 24);

        // 2) WAV 44.1k/16-bit Stereo
        let p_wav16 = tmp.join("cd_44k_16b_st.wav");
        let opts_cd = media::ExportOptions {
            format: media::ExportFormat::Wav,
            sample_rate: 44100,
            wav_bit_depth: media::WavBitDepth::Int16,
            mp3_bitrate_kbps: 320,
            channels: media::ExportChannels::Stereo,
        };
        media::export_audio(&p_wav16, &buf, &opts_cd).expect("export wav 44.1k/16b");
        let r16 = hound::WavReader::open(&p_wav16).unwrap();
        assert_eq!(r16.spec().sample_rate, 44100);
        assert_eq!(r16.spec().bits_per_sample, 16);
        assert_eq!(r16.spec().channels, 2);

        // 3) MP3 192 kbps
        let p_mp3 = tmp.join("out_192.mp3");
        let opts_mp3 = media::ExportOptions {
            format: media::ExportFormat::Mp3,
            sample_rate: 48000,
            wav_bit_depth: media::WavBitDepth::Int24,
            mp3_bitrate_kbps: 192,
            channels: media::ExportChannels::KeepOriginal,
        };
        media::export_audio(&p_mp3, &buf, &opts_mp3).expect("export mp3 192k");
        assert!(std::fs::metadata(&p_mp3).unwrap().len() > 1000);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_wav_mp3_and_project_roundtrip() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let buf = make_tone(1, sr, 0.5, 0.6);
        proj.insert_buffer_on_track(0, 0, buf.clone(), "Test".into());
        proj.add_marker(sr as u64 / 4, Some("M1".into()));

        let tmp = std::env::temp_dir().join("qep_unit_test_roundtrip");
        let _ = std::fs::remove_dir_all(&tmp);

        // Save as `Emisija.obae` -> automatically creates parent folder `Emisija/Emisija.obae` + `Emisija/media/`
        let req_path = tmp.join("Emisija.obae");
        let saved_file = proj.save_project(&req_path).expect("save .obae project");
        assert_eq!(saved_file, tmp.join("Emisija").join("Emisija.obae"));
        assert!(saved_file.is_file());
        assert!(tmp.join("Emisija").join("media").is_dir());

        // Re-saving directly to `Emisija/Emisija.obae` must NOT double-nest `Emisija/Emisija/`!
        let resaved_file = proj.save_project(&saved_file).expect("resave .obae");
        assert_eq!(resaved_file, saved_file);

        // Load directly from the `.obae` file
        let loaded = Project::load_project(&saved_file).expect("load .obae project");
        assert_eq!(loaded.name, "Emisija");
        assert_eq!(loaded.sample_rate, sr);
        assert_eq!(loaded.tracks[0].clips.len(), 1);
        assert_eq!(loaded.markers.len(), 1);

        // Also still loads when given the parent folder
        let loaded_from_dir = Project::load_project(&tmp.join("Emisija")).expect("load folder");
        assert_eq!(loaded_from_dir.tracks[0].clips.len(), 1);

        let wav_path = tmp.join("out.wav");
        let mp3_path = tmp.join("out.mp3");
        media::export_wav(&wav_path, &buf, 24).expect("export wav");
        media::export_mp3(&mp3_path, &buf, 256).expect("export mp3");
        assert!(wav_path.exists());
        assert!(mp3_path.exists());

        // Reload exported WAV & MP3 via symphonia
        let wav_re = media::load_audio_file(&wav_path, 99, sr).expect("reload wav");
        let mp3_re = media::load_audio_file(&mp3_path, 100, sr).expect("reload mp3");
        assert_eq!(wav_re.len(), buf.len());
        assert!(mp3_re.len() > sr as u64 / 3);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_make_mono_from_clip_and_track() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let len = 4800;
        let stereo_buf = Arc::new(AudioBuffer::new(
            77,
            "DualMic".into(),
            sr,
            vec![0.8_f32; len],
            Some(vec![-0.3_f32; len]),
        ));
        proj.insert_buffer_on_track(0, 0, stereo_buf.clone(), "ClipA".into());
        proj.insert_buffer_on_track(0, len as u64, stereo_buf, "ClipB".into());
        let clip_a_id = proj.tracks[0].clips[0].id;

        // Make single clip mono from Right channel -> adds new mono item in Clip List, original clip untouched!
        let name_r = proj
            .make_clip_mono_to_clip_list(0, clip_a_id, MonoSource::Right)
            .expect("clip mono R");
        assert!(name_r.contains("_R_mono_"));
        assert!(proj.tracks[0].clips[0].source.is_stereo());
        let cl_item = proj.clip_list.last().unwrap();
        assert!(!cl_item.buffer.is_stereo());
        assert!((cl_item.buffer.left[10] - (-0.3)).abs() < 1e-5);

        // Make entire track mono from Left channel -> adds new mono item in Clip List spanning both clips!
        let name_l = proj
            .make_track_mono_to_clip_list(0, MonoSource::Left)
            .expect("track mono L");
        assert!(name_l.contains("_L_mono_"));
        let cl_item2 = proj.clip_list.last().unwrap();
        assert!(!cl_item2.buffer.is_stereo());
        assert_eq!(cl_item2.buffer.len(), (len * 2) as u64);
        assert!((cl_item2.buffer.left[len + 10] - 0.8).abs() < 1e-5);
    }

    #[test]
    fn test_track_3band_eq_and_one_knob_comp_dsp() {
        let sr = 48000;
        let mut dsp = TrackChannelDsp::new(sr);

        // 1) Bypass passes signal identically
        let (l, r) = dsp.process_sample(
            0.5,
            -0.25,
            TrackEqSettings::default(),
            TrackCompSettings::default(),
        );
        assert!((l - 0.5).abs() < 1e-5);
        assert!((r - (-0.25)).abs() < 1e-5);
        assert_eq!(dsp.last_gr_db, 0.0);

        // 2) 4-Band EQ High shelf (15.0 kHz) boosts 15 kHz sine noticeably & Hi-Mid (3.5 kHz) boosts 3.5 kHz
        let eq_boost = TrackEqSettings {
            enabled: true,
            low_db: 0.0,
            mid_db: 0.0,
            high_mid_db: 0.0,
            high_db: 9.0,
        };
        let mut max_out = 0.0_f32;
        for i in 0..4800 {
            let x = ((i as f32 / sr as f32) * 15000.0 * std::f32::consts::TAU).sin() * 0.2;
            let (ol, _) = dsp.process_sample(x, x, eq_boost, TrackCompSettings::default());
            if i > 1000 {
                max_out = max_out.max(ol.abs());
            }
        }
        assert!(max_out > 0.30, "Expected 15 kHz high-shelf boost > 0.30, got {}", max_out);

        dsp.reset();
        let eq_himid = TrackEqSettings {
            enabled: true,
            low_db: 0.0,
            mid_db: 0.0,
            high_mid_db: 9.0,
            high_db: 0.0,
        };
        let mut max_hm = 0.0_f32;
        for i in 0..4800 {
            let x = ((i as f32 / sr as f32) * 3500.0 * std::f32::consts::TAU).sin() * 0.2;
            let (ol, _) = dsp.process_sample(x, x, eq_himid, TrackCompSettings::default());
            if i > 1000 {
                max_hm = max_hm.max(ol.abs());
            }
        }
        assert!(max_hm > 0.40, "Expected 3.5 kHz hi-mid boost > 0.40, got {}", max_hm);

        // 3) One-Knob 1:2.4 Compressor reduces gain on loud signal (10ms attack / 200ms release)
        dsp.reset();
        let comp = TrackCompSettings {
            enabled: true,
            amount: 0.6,
        }; // Threshold = -21.6 dB
        for _ in 0..4800 {
            let _ = dsp.process_sample(0.8, 0.8, TrackEqSettings::default(), comp);
        }
        assert!(
            dsp.last_gr_db > 5.0,
            "Expected significant GR on -2dBFS signal at -21.6dB threshold, got {}",
            dsp.last_gr_db
        );
    }

    #[test]
    fn test_multi_track_selection_sum_to_clip_list() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        proj.add_track(); // 3 tracks total
        proj.add_track(); // 4 tracks total

        let len = 4800_usize; // 100ms
        let buf1 = Arc::new(AudioBuffer::new(1, "T1".into(), sr, vec![0.25_f32; len], None));
        let buf2 = Arc::new(AudioBuffer::new(2, "T2".into(), sr, vec![0.35_f32; len], None));
        let buf3 = Arc::new(AudioBuffer::new(3, "T3".into(), sr, vec![0.10_f32; len], None));
        let buf4 = Arc::new(AudioBuffer::new(4, "T4".into(), sr, vec![0.40_f32; len], None));

        proj.insert_buffer_on_track(0, 0, buf1, "T1".into());
        proj.insert_buffer_on_track(1, 0, buf2, "T2".into());
        proj.insert_buffer_on_track(2, 0, buf3, "T3".into());
        proj.insert_buffer_on_track(3, 0, buf4, "T4".into());
        proj.tracks[2].mute = true; // Muted track should NOT leak into the sum

        // Select Tracks 1, 2, 3 simultaneously (Track 4 is NOT selected)
        proj.select_track_range(0, 2);
        assert_eq!(proj.active_selected_tracks(), vec![0, 1, 2]);
        assert_eq!(proj.selected_tracks_label(), "T1+T2+T3");

        proj.sel_start = 1000;
        proj.sel_end = 3000;

        let clip_id = proj
            .copy_selection_to_clip_list()
            .expect("multi-track sum should add to clip list");
        let item = proj
            .clip_list
            .iter()
            .find(|c| c.id == clip_id)
            .expect("clip item exists");

        assert!(item.name.starts_with("Sum T1+T2+T3"));
        assert_eq!(item.buffer.len(), 2000);
        // Sum of Track 1 (0.25) + Track 2 (0.35), skipping muted Track 3 & unselected Track 4
        let mid = item.buffer.left[1000];
        assert!(
            (mid - 0.60).abs() < 1e-4,
            "Expected summed amplitude 0.60 (0.25 + 0.35), got {}",
            mid
        );

        // Toggle off Track 2 -> only T1+T3 remain selected
        proj.toggle_track_selected(1);
        assert_eq!(proj.active_selected_tracks(), vec![0, 2]);
    }

    #[test]
    fn test_split_clip_by_selection_creates_left_mid_right() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let len = 4800_usize;
        let samples: Vec<f32> = (0..len).map(|i| i as f32 / len as f32).collect();
        let buf = Arc::new(AudioBuffer::new(1, "Interview".into(), sr, samples, None));
        proj.insert_buffer_on_track(0, 0, buf, "Interview".into());
        let orig_id = proj.tracks[0].clips[0].id;

        // Split [1000..2500) -> creates Left [0..1000), Mid [1000..2500), Right [2500..4800)
        let (mid_id, ms, me) = proj
            .split_clip_by_selection(0, orig_id, 1000, 2500)
            .expect("should split into 3 clips");
        assert_eq!((ms, me), (1000, 2500));
        assert_eq!(proj.tracks[0].clips.len(), 3);

        let c0 = &proj.tracks[0].clips[0];
        let c1 = &proj.tracks[0].clips[1];
        let c2 = &proj.tracks[0].clips[2];
        assert_eq!((c0.timeline_start, c0.source_offset, c0.length), (0, 0, 1000));
        assert_eq!((c1.id, c1.timeline_start, c1.source_offset, c1.length), (mid_id, 1000, 1000, 1500));
        assert_eq!((c2.timeline_start, c2.source_offset, c2.length), (2500, 2500, 2300));

        // Calling again on the already-isolated middle clip returns None (no-op)
        assert!(proj.split_clip_by_selection(0, mid_id, 1000, 2500).is_none());

        // Single Undo restores original single clip
        assert!(proj.undo());
        assert_eq!(proj.tracks[0].clips.len(), 1);
        assert_eq!(proj.tracks[0].clips[0].length, 4800);
    }

    #[test]
    fn test_remove_selected_tracks_and_stereo_out_limiter() {
        use crate::dsp::MasterLimiterSettings;

        let sr = 48000;
        let mut proj = Project::new(sr);
        proj.add_track();
        proj.add_track();
        proj.add_track(); // 5 tracks total
        assert_eq!(proj.track_count(), 5);

        // Select Tracks 2, 3, 4 (indices 1..=3) and remove all 3 in ONE step!
        proj.select_track_range(1, 3);
        assert_eq!(proj.remove_selected_tracks(), 3);
        assert_eq!(proj.track_count(), 2);
        assert!(proj.undo());
        assert_eq!(proj.track_count(), 5);

        // Selecting ALL tracks still preserves at least 1 track
        proj.select_all_tracks();
        assert_eq!(proj.remove_selected_tracks(), 4);
        assert_eq!(proj.track_count(), 1);

        // Stereo Out Brickwall Limiter strictly pins hot +6 dB signal to -1.0 dBFS ceiling!
        let mut m_dsp = MasterBusDsp::new(sr);
        let m_cfg = MasterBusSettings {
            volume_db: 0.0,
            eq: TrackEqSettings::default(),
            comp: TrackCompSettings::default(),
            limiter: MasterLimiterSettings {
                enabled: true,
                drive_db: 6.0,
                ceiling_db: -1.0,
                release_ms: 80.0,
            },
        };
        let ceiling_lin = db_to_linear(-1.0);
        let mut max_peak = 0.0_f32;
        for _ in 0..2400 {
            let (ol, or) = m_dsp.process_sample(0.95, -0.95, m_cfg);
            max_peak = max_peak.max(ol.abs()).max(or.abs());
        }
        assert!(
            max_peak <= ceiling_lin + 1e-4,
            "Limiter should pin peak <= {:.4}, got {:.4}",
            ceiling_lin,
            max_peak
        );
        assert!(m_dsp.last_lim_gr_db > 5.0, "Expected >5dB limiter GR");
    }

    #[test]
    fn test_track_soft_limiter_rescues_spiky_field_recording_and_bakes_cleanly() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        // Synthetic awful field recording: 0.5s quiet speech at -24 dB (0.063)
        // with sudden huge -0.2 dB (0.98) mic bumps!
        let n = sr as usize / 2;
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / sr as f32;
            let voice = (2.0 * std::f32::consts::PI * 300.0 * t).sin() * 0.063;
            let spike = if (i % 6000) < 200 { 0.98 } else { 0.0 };
            samples.push((voice + spike).clamp(-1.0, 1.0));
        }
        let buf = Arc::new(AudioBuffer::new(1, "FieldRec".into(), sr, samples, None));
        proj.insert_buffer_on_track(0, 0, buf, "FieldRec".into());
        proj.tracks[0].slm = TrackSoftLimiterSettings {
            enabled: true,
            amount: 0.75,
            ceiling_db: -3.0, // ~0.708 linear ceiling
        };

        assert!(proj.bake_soft_limiter_on_track(0));
        assert!(!proj.tracks[0].slm.enabled);
        let baked = &proj.tracks[0].clips[0].source.left;
        let max_pk = baked.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            max_pk <= 0.72,
            "Baked SLM must cap wild spikes at -3 dBFS (~0.708), got {}",
            max_pk
        );
        let quiet_rms: f32 = (baked[3000..5000]
            .iter()
            .map(|s| s * s)
            .sum::<f32>()
            / 2000.0)
            .sqrt();
        assert!(
            quiet_rms > 0.06,
            "SLM should lift quiet speech cleanly (got RMS {})",
            quiet_rms
        );
        // Full Undo restores original raw clip
        assert!(proj.undo());
        assert!(proj.tracks[0].slm.enabled);
    }

    #[test]
    fn test_multi_track_select_all_delete_erase_crop_and_clipboard() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        proj.add_track(); // 3 tracks total
        let tone1 = Arc::new(AudioBuffer::new(1, "T1".into(), sr, vec![0.4; 48000], None));
        let tone2 = Arc::new(AudioBuffer::new(2, "T2".into(), sr, vec![0.5; 48000], None));
        let tone3 = Arc::new(AudioBuffer::new(3, "T3".into(), sr, vec![0.6; 48000], None));

        proj.insert_buffer_on_track(0, 0, tone1, "Clip1".into());
        proj.insert_buffer_on_track(1, 12000, tone2, "Clip2".into());
        proj.insert_buffer_on_track(2, 24000, tone3, "Clip3".into());
        assert!(proj.modified);

        // 1. Select all tracks + Cmd+A + Delete -> deletes clips from ALL tracks in 1 Undo step!
        proj.select_all_tracks();
        proj.select_all_on_track();
        assert_eq!(proj.selection_range(), Some((0, 72000)));
        assert!(proj.ripple_delete_selection());
        assert!(proj.tracks[0].clips.is_empty());
        assert!(proj.tracks[1].clips.is_empty());
        assert!(proj.tracks[2].clips.is_empty());

        // Single Undo restores all 3 tracks!
        assert!(proj.undo());
        assert_eq!(proj.tracks[0].clips.len(), 1);
        assert_eq!(proj.tracks[1].clips.len(), 1);
        assert_eq!(proj.tracks[2].clips.len(), 1);

        // 2. Mouse drag across Track 0..=1 -> Erase clears range on Track 0 and Track 1, leaves Track 2 intact
        proj.select_track_range(0, 1);
        proj.sel_start = 12000;
        proj.sel_end = 36000;
        assert!(proj.erase_selection());
        assert_eq!(proj.tracks[0].clips.len(), 2); // split around [12000, 36000)
        assert_eq!(proj.tracks[1].clips.len(), 1); // right remainder [36000, 60000)
        assert_eq!(proj.tracks[2].clips.len(), 1); // untouched!
        assert_eq!(proj.tracks[2].clips[0].timeline_start, 24000);
        assert!(proj.undo());

        // 3. Multi-track Copy & Paste across Track 0..=1
        proj.select_track_range(0, 1);
        proj.sel_start = 12000;
        proj.sel_end = 24000;
        assert!(proj.copy_selection());
        proj.focused_track = 0;
        proj.playhead = 80000;
        assert!(proj.paste_at_playhead());
        assert_eq!(proj.tracks[0].end_sample(), 92000);
        assert_eq!(proj.tracks[1].end_sample(), 92000);
        assert_eq!(proj.playhead, 92000);
    }

    #[test]
    fn test_clip_fade_curve_math_and_audio_envelope() {
        use crate::model::eval_fade_curve;

        // Endpoints are always exact 0.0 and 1.0 for every curve shape
        for &c in &[-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
            assert!((eval_fade_curve(0.0, c) - 0.0).abs() < 1e-6);
            assert!((eval_fade_curve(1.0, c) - 1.0).abs() < 1e-6);
        }
        // Linear midpoint == 0.5; Convex (+curve) > 0.5 (bows UP); Concave (-curve) < 0.5 (bows DOWN)
        assert!((eval_fade_curve(0.5, 0.0) - 0.5).abs() < 1e-5);
        assert!(eval_fade_curve(0.5, 0.6) > 0.70);
        assert!(eval_fade_curve(0.5, -0.6) < 0.25);

        // Verify TrackClip::sample_lr_at_timeline applies curved fade-in & fade-out accurately
        let sr = 48000;
        let mut proj = Project::new(sr);
        let dc = Arc::new(AudioBuffer::new(1, "DC".into(), sr, vec![1.0; 1000], None));
        proj.insert_buffer_on_track(0, 0, dc, "DC".into());
        let clip = &mut proj.tracks[0].clips[0];
        clip.fade_in_samples = 400;
        clip.fade_in_curve = 0.7;   // convex upward bow
        clip.fade_out_samples = 400;
        clip.fade_out_curve = -0.7; // concave downward scoop

        let (mid_in, _) = clip.sample_lr_at_timeline(200).unwrap();
        let (mid_flat, _) = clip.sample_lr_at_timeline(500).unwrap();
        let (mid_out, _) = clip.sample_lr_at_timeline(800).unwrap();
        assert!(mid_in > 0.72, "Convex fade-in midpoint should be > 0.72, got {}", mid_in);
        assert!((mid_flat - 1.0).abs() < 1e-6);
        assert!(mid_out < 0.22, "Concave fade-out midpoint should be < 0.22, got {}", mid_out);
    }

    #[test]
    fn test_auto_overlap_xfade_matches_overlap_length() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let a = Arc::new(AudioBuffer::new(1, "A".into(), sr, vec![0.5; 20000], None));
        let b = Arc::new(AudioBuffer::new(2, "B".into(), sr, vec![0.5; 20000], None));
        proj.insert_buffer_on_track(0, 0, a, "A".into());
        proj.insert_buffer_on_track(0, 25000, b, "B".into());
        let b_id = proj.tracks[0].clips[1].id;

        // Overlap B onto A by exactly 6000 samples (14000..20000)
        proj.move_clip_no_undo(0, b_id, 0, 14000);
        assert_eq!(proj.tracks[0].clips[0].fade_out_samples, 6000);
        assert_eq!(proj.tracks[0].clips[1].fade_in_samples, 6000);
        assert!(proj.tracks[0].clips[0].auto_fade_out);
        assert!(proj.tracks[0].clips[1].auto_fade_in);

        // Shrink overlap to 2500 samples (17500..20000) -> auto crossfade matches 2500 live
        proj.move_clip_no_undo(0, b_id, 0, 17500);
        assert_eq!(proj.tracks[0].clips[0].fade_out_samples, 2500);
        assert_eq!(proj.tracks[0].clips[1].fade_in_samples, 2500);

        // Pull B completely off A -> auto-overlap fades cleanly reset to 0
        proj.move_clip_no_undo(0, b_id, 0, 22000);
        assert_eq!(proj.tracks[0].clips[0].fade_out_samples, 0);
        assert_eq!(proj.tracks[0].clips[1].fade_in_samples, 0);
    }

    #[test]
    fn test_clear_all_markers_and_undo() {
        let mut proj = Project::new(48000);
        proj.add_marker(48000, None);
        proj.add_marker(96000, None);
        proj.add_marker(144000, None);
        assert_eq!(proj.markers.len(), 3);

        let cleared = proj.clear_all_markers();
        assert_eq!(cleared, 3);
        assert!(proj.markers.is_empty());

        assert!(proj.undo());
        assert_eq!(proj.markers.len(), 3);
    }

    #[test]
    fn test_clip_group_move_duplicate_remove_and_delete() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        proj.add_track();
        proj.add_track();
        let a = Arc::new(AudioBuffer::new(1, "A".into(), sr, vec![0.4; 10000], None));
        let b = Arc::new(AudioBuffer::new(2, "B".into(), sr, vec![0.4; 10000], None));
        let c = Arc::new(AudioBuffer::new(3, "C".into(), sr, vec![0.4; 10000], None));
        proj.insert_buffer_on_track(0, 1000, a, "A".into());
        proj.insert_buffer_on_track(1, 5000, b, "B".into());
        proj.insert_buffer_on_track(2, 9000, c, "C".into());
        let id_a = proj.tracks[0].clips[0].id;
        let id_b = proj.tracks[1].clips[0].id;
        let id_c = proj.tracks[2].clips[0].id;

        // 1. Group all 3 clips across tracks 0, 1, 2
        let gid = proj.group_clips(&[(0, id_a), (1, id_b), (2, id_c)]).unwrap();
        assert_eq!(proj.clips_in_group(gid).len(), 3);

        // 2. Synced group move (+4000 samples, +1 track down)
        let mut items = vec![
            (id_a, 0, 0, 1000),
            (id_b, 1, 1, 5000),
            (id_c, 2, 2, 9000),
        ];
        proj.move_clip_group_no_undo(&mut items, 4000, 1);
        assert_eq!(proj.tracks[1].clips[0].id, id_a);
        assert_eq!(proj.tracks[1].clips[0].timeline_start, 5000);
        assert_eq!(proj.tracks[2].clips[0].id, id_b);
        assert_eq!(proj.tracks[2].clips[0].timeline_start, 9000);
        assert_eq!(proj.tracks[3].clips[0].id, id_c);
        assert_eq!(proj.tracks[3].clips[0].timeline_start, 13000);

        // 3. Alt/Option+Drag duplicate creates an independent Clip Group
        let orig_members = proj.clips_in_group(gid);
        let duped = proj.duplicate_clips_in_place_no_undo(&orig_members, true);
        assert_eq!(duped.len(), 3);
        let dup_gid = proj.clip_group_id(duped[0].0, duped[0].1).unwrap();
        assert_ne!(dup_gid, gid);
        assert_eq!(proj.clips_in_group(dup_gid).len(), 3);

        // 4. Remove one clip from original group -> leaves 2 in original group
        assert!(proj.remove_clip_from_group(3, id_c));
        assert!(proj.clip_group_id(3, id_c).is_none());
        assert_eq!(proj.clips_in_group(gid).len(), 2);

        // 5. Remove another -> only 1 remains, so singleton group auto-clears!
        assert!(proj.remove_clip_from_group(2, id_b));
        assert!(proj.clip_group_id(1, id_a).is_none());

        // 6. Delete duplicate group in 1 step -> deletes all 3 duplicates, Undo restores all 3!
        let del = proj.delete_clip_or_group(duped[0].0, duped[0].1);
        assert_eq!(del, 3);
        assert!(proj.clips_in_group(dup_gid).is_empty());
        assert!(proj.undo());
        assert_eq!(proj.clips_in_group(dup_gid).len(), 3);
    }

    #[test]
    fn test_split_clips_at_playhead_single_and_group_undo() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let a = Arc::new(AudioBuffer::new(1, "A".into(), sr, vec![0.5; 20000], None));
        let b = Arc::new(AudioBuffer::new(2, "B".into(), sr, vec![0.5; 20000], None));
        proj.insert_buffer_on_track(0, 0, a, "A".into());
        proj.insert_buffer_on_track(1, 0, b, "B".into());
        let id_a = proj.tracks[0].clips[0].id;
        let id_b = proj.tracks[1].clips[0].id;

        // 1. Single ungrouped split on focused track 0 at sample 8000
        proj.select_only_track(0);
        proj.playhead = 8000;
        assert_eq!(proj.split_clips_at_playhead(), 1);
        assert_eq!(proj.tracks[0].clips.len(), 2);
        assert_eq!(proj.tracks[0].clips[0].timeline_start, 0);
        assert_eq!(proj.tracks[0].clips[0].length, 8000);
        assert_eq!(proj.tracks[0].clips[1].timeline_start, 8000);
        assert_eq!(proj.tracks[0].clips[1].source_offset, 8000);
        assert_eq!(proj.tracks[0].clips[1].length, 12000);
        assert_eq!(proj.tracks[1].clips.len(), 1); // track 1 untouched

        // Undo restores single clip cleanly
        assert!(proj.undo());
        assert_eq!(proj.tracks[0].clips.len(), 1);

        // 2. Grouped split across Track 0 & Track 1: splitting Track 0 splits both & groups right halves!
        let gid = proj.group_clips(&[(0, id_a), (1, id_b)]).unwrap();
        proj.select_only_track(0);
        proj.playhead = 10000;
        assert_eq!(proj.split_clips_at_playhead(), 2);
        assert_eq!(proj.tracks[0].clips.len(), 2);
        assert_eq!(proj.tracks[1].clips.len(), 2);
        assert_eq!(proj.tracks[0].clips[0].group_id, Some(gid));
        assert_eq!(proj.tracks[1].clips[0].group_id, Some(gid));
        let rgid = proj.tracks[0].clips[1].group_id.unwrap();
        assert_ne!(rgid, gid);
        assert_eq!(proj.tracks[1].clips[1].group_id, Some(rgid));
    }

    #[test]
    fn test_clip_mute_trim_pan_and_track_limiter() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let a = Arc::new(AudioBuffer::new(1, "A".into(), sr, vec![0.8; 20000], None));
        proj.insert_buffer_on_track(0, 1000, a, "A".into());
        let id_a = proj.tracks[0].clips[0].id;

        // 1. Non-destructive Clip Trim Start & End
        proj.trim_clip_start_no_undo(0, id_a, 5000);
        assert_eq!(proj.tracks[0].clips[0].timeline_start, 5000);
        assert_eq!(proj.tracks[0].clips[0].source_offset, 4000);
        assert_eq!(proj.tracks[0].clips[0].length, 16000);

        proj.trim_clip_end_no_undo(0, id_a, 15000);
        assert_eq!(proj.tracks[0].clips[0].length, 10000);

        // Expand back out to full source range cleanly
        proj.trim_clip_start_no_undo(0, id_a, 0);
        assert_eq!(proj.tracks[0].clips[0].timeline_start, 1000);
        assert_eq!(proj.tracks[0].clips[0].source_offset, 0);

        // 2. Non-destructive Clip Mute silences sample output & toggles back cleanly
        assert_eq!(proj.toggle_mute_clips(&[(0, id_a)]), Some(true));
        assert!(proj.tracks[0].clips[0].muted);
        assert!(proj.tracks[0].clips[0].sample_lr_at_timeline(5000).is_none());
        assert_eq!(proj.toggle_mute_clips(&[(0, id_a)]), Some(false));
        assert!(proj.tracks[0].clips[0].sample_lr_at_timeline(5000).is_some());

        // 3. Pan gains: center = (1, 1), full left = (1, 0), full right = (0, 1)
        let (cl, cr) = pan_gains(0.0);
        assert!((cl - 1.0).abs() < 1e-5 && (cr - 1.0).abs() < 1e-5);
        let (ll, lr) = pan_gains(-1.0);
        assert!((ll - 1.0).abs() < 1e-5 && lr.abs() < 1e-4);
        let (rl, rr) = pan_gains(1.0);
        assert!(rl.abs() < 1e-4 && (rr - 1.0).abs() < 1e-5);

        // 4. Per-track Brickwall Limiter (LIM) clamps loud signal to ceiling
        let mut dsp = TrackChannelDsp::new(sr);
        let lim = MasterLimiterSettings {
            enabled: true,
            drive_db: 6.0,
            ceiling_db: -6.0, // ~0.5012 linear
            release_ms: 80.0,
        };
        let ceil_lin = 10.0_f32.powf(-6.0 / 20.0);
        for _ in 0..200 {
            let (ol, or) = dsp.process_sample_channel(
                0.9,
                0.9,
                TrackEqSettings::default(),
                TrackCompSettings::default(),
                TrackSoftLimiterSettings::default(),
                TrackDelaySettings::default(),
                TrackReverbSettings::default(),
                lim,
            );
            assert!(ol.abs() <= ceil_lin + 1e-4);
            assert!(or.abs() <= ceil_lin + 1e-4);
        }
        assert!(dsp.last_lim_gr_db > 4.0);
    }

    #[test]
    fn test_clip_fx_pan_eq_and_tdaw_roundtrip() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let tone = Arc::new(AudioBuffer::new(1, "ClipFXTest".into(), sr, vec![0.5; 4800], None));
        proj.insert_buffer_on_track(0, 0, tone, "ClipFXTest".into());
        {
            let clip = &mut proj.tracks[0].clips[0];
            clip.fx.pan = -1.0; // Hard Left
            clip.fx.eq.enabled = true;
            clip.fx.eq.mid_db = 3.0;
            assert!(clip.fx.is_active());
            assert!(clip.fx.has_dsp());
        }

        // Offline render respects per-clip Pan (L loud, R silent!)
        let rendered = proj.render_track_range(0, 0, 4800, true, "fx_chk");
        let l_peak = rendered.left[2000..4000]
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);
        let r_peak = rendered
            .right
            .as_ref()
            .expect("stereo output when panned")[2000..4000]
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);
        assert!(l_peak > 0.3, "Hard-left Clip FX pan should keep L strong (got {})", l_peak);
        assert!(r_peak < 1e-3, "Hard-left Clip FX pan should silence R (got {})", r_peak);

        // Master bypass (`fx.enabled = false`) disables Clip FX cleanly while preserving settings!
        proj.tracks[0].clips[0].fx.enabled = false;
        assert!(!proj.tracks[0].clips[0].fx.is_active());
        assert!(proj.tracks[0].clips[0].fx.has_any_configured());
        let bypassed = proj.render_track_range(0, 0, 4800, true, "fx_byp");
        assert!(bypassed.right.is_none(), "Bypassed mono clip FX should stay mono");
        proj.tracks[0].clips[0].fx.enabled = true;
        assert!(proj.tracks[0].clips[0].fx.is_active());

        // Save & load `.tdaw` roundtrip preserves Clip FX!
        let tmp = std::env::temp_dir().join("tinydaw_clip_fx_roundtrip");
        let _ = std::fs::remove_dir_all(&tmp);
        let saved = proj.save_project(&tmp.join("Session.tdaw")).expect("save .tdaw");
        assert!(saved.to_string_lossy().ends_with("Session.tdaw"));
        let loaded = Project::load_project(&saved).expect("load .tdaw");
        let lclip = &loaded.tracks[0].clips[0];
        assert!((lclip.fx.pan - (-1.0)).abs() < 1e-5);
        assert!(lclip.fx.eq.enabled);
        assert!((lclip.fx.eq.mid_db - 3.0).abs() < 1e-5);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_clip_reverse_export_and_mono_override_in_place() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        let left = vec![0.1, 0.2, 0.3, 0.4, 0.5];
        let right = vec![-0.9, -0.8, -0.7, -0.6, -0.5];
        let buf = Arc::new(AudioBuffer::new(1, "StereoClip".into(), sr, left, Some(right)));
        proj.insert_buffer_on_track(0, 0, buf, "StereoClip".into());
        let cid = proj.tracks[0].clips[0].id;

        // 1. Export Reversed to Clip List
        let (rev_id, rev_name) = proj
            .export_clip_reversed_to_clip_list(0, cid)
            .expect("reverse export");
        assert!(rev_name.ends_with("_REV"));
        let rev_item = proj.clip_list.iter().find(|c| c.id == rev_id).unwrap();
        assert!((rev_item.buffer.left[0] - 0.5).abs() < 1e-5);
        assert!((rev_item.buffer.left[4] - 0.1).abs() < 1e-5);
        assert!((rev_item.buffer.right.as_ref().unwrap()[0] - (-0.5)).abs() < 1e-5);
        assert!((rev_item.buffer.right.as_ref().unwrap()[4] - (-0.9)).abs() < 1e-5);

        // 2. LEFT MONO Override (in-place dual-mono L -> L+R)
        assert!(proj.override_clip_mono_in_place(0, cid, false));
        {
            let c = &proj.tracks[0].clips[0];
            assert!((c.source.left[0] - 0.1).abs() < 1e-5);
            assert!((c.source.right.as_ref().unwrap()[0] - 0.1).abs() < 1e-5);
        }

        // Undo restores original stereo right channel (-0.9)
        assert!(proj.undo());
        assert!((proj.tracks[0].clips[0].source.right.as_ref().unwrap()[0] - (-0.9)).abs() < 1e-5);

        // 3. RIGHT MONO Override (in-place dual-mono R -> L+R)
        assert!(proj.override_clip_mono_in_place(0, cid, true));
        {
            let c = &proj.tracks[0].clips[0];
            assert!((c.source.left[0] - (-0.9)).abs() < 1e-5);
            assert!((c.source.right.as_ref().unwrap()[0] - (-0.9)).abs() < 1e-5);
        }
    }

    #[test]
    fn test_crash_recovery_snapshot_and_audio_extraction() {
        let sr = 48000;
        let mut proj = Project::new(sr);
        proj.name = "LiveBroadcast".to_string();
        let tone1 = make_tone(101, sr, 0.25, 0.6);
        let tone2 = make_tone(102, sr, 0.15, 0.4);
        proj.insert_buffer_on_track(0, 4800, tone1, "HostMic".into());
        proj.tracks[0].clips[0].fx.pan = 0.5;
        proj.add_to_clip_list(tone2, Some("Jingle".into()), None);

        let tmp = std::env::temp_dir().join("tinydaw_crash_recovery_test");
        let _ = std::fs::remove_dir_all(&tmp);

        // 1. Write atomic recovery snapshot twice (second write skips existing WAVs cleanly)
        let snap = proj.build_recovery_snapshot();
        snap.write_to_dir(&tmp).expect("write recovery snapshot #1");
        snap.write_to_dir(&tmp).expect("write recovery snapshot #2");

        // 2. Peek info matches
        let (peek_name, peek_cnt) = Project::peek_recovery_info(&tmp).expect("peek recovery");
        assert_eq!(peek_name, "LiveBroadcast");
        assert_eq!(peek_cnt, 2);

        // 3. Restore Project reloads full tracks, clips, Clip FX, and Clip List
        let restored = Project::load_project(&tmp.join("autosave.tdaw")).expect("restore project");
        assert_eq!(restored.name, "LiveBroadcast");
        assert_eq!(restored.tracks[0].clips.len(), 1);
        assert!((restored.tracks[0].clips[0].fx.pan - 0.5).abs() < 1e-5);
        assert_eq!(restored.clip_list.len(), 1);
        assert_eq!(restored.clip_list[0].name, "Jingle");

        // 4. Restore Audio rescues all WAV assets with original clip names
        let rescued = Project::load_recovery_audio_buffers(&tmp, sr, 500);
        assert_eq!(rescued.len(), 2);
        let names: Vec<&str> = rescued.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"HostMic"));
        assert!(names.contains(&"Jingle"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
