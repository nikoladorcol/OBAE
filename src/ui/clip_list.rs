use crate::model::format_timecode_full;
use crate::model::project::Project;
use crate::ui::{MOD_ALT, MOD_PRIMARY};
use egui::{Color32, FontId, RichText, Rounding, Stroke, Ui};

#[derive(Clone, Debug)]
pub enum ClipListAction {
    OpenFileToClipList,
    SaveSelectedClip(u64),
    BulkExportClips(Vec<u64>),
    PlayClip(u64),
    StopClipPreview,
    InsertClipOnFocusedTrack(u64),
    InsertClipAtTrackBeginning(u64),
    AppendClipToFocusedTrack(u64),
    RemoveClip(u64),
    RemoveSelectedClips(Vec<u64>),
    RemoveAllClips,
    CopySelectionToClipList,
    CopyInvertedToClipList,
    StartDragClip(u64),
    HidePanel,
}

pub struct ClipListUiState {
    pub renaming_id: Option<u64>,
    pub rename_buf: String,
    pub sort_name_asc: bool,
    pub sort_len_asc: bool,
    /// Multi-selected clip IDs for bulk export (keeps exact Clip List filenames!).
    pub selected_ids: Vec<u64>,
}

impl Default for ClipListUiState {
    fn default() -> Self {
        Self {
            renaming_id: None,
            rename_buf: String::new(),
            sort_name_asc: true,
            sort_len_asc: true,
            selected_ids: Vec::new(),
        }
    }
}

impl ClipListUiState {
    /// Keep `selected_ids` synced with existing clips in `project.clip_list`.
    pub fn sanitize(&mut self, project: &Project) {
        self.selected_ids
            .retain(|id| project.clip_list.iter().any(|c| c.id == *id));
        if self.selected_ids.is_empty() {
            if let Some(id) = project.selected_clip_list_id {
                if project.clip_list.iter().any(|c| c.id == id) {
                    self.selected_ids.push(id);
                }
            }
        }
    }

    pub fn is_selected(&self, id: u64) -> bool {
        self.selected_ids.contains(&id)
    }

    pub fn select_only(&mut self, id: u64) {
        self.selected_ids.clear();
        self.selected_ids.push(id);
    }

    pub fn toggle(&mut self, id: u64) {
        if let Some(p) = self.selected_ids.iter().position(|&x| x == id) {
            if self.selected_ids.len() > 1 {
                self.selected_ids.remove(p);
            }
        } else {
            self.selected_ids.push(id);
        }
    }
}

pub fn draw_clip_list_panel(
    ui: &mut Ui,
    project: &mut Project,
    state: &mut ClipListUiState,
    is_preview_playing: bool,
) -> Vec<ClipListAction> {
    let mut actions = Vec::new();
    state.sanitize(project);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("CLIP LIST")
                .font(FontId::monospace(12.0))
                .color(Color32::from_rgb(220, 226, 235))
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("▶")
                            .font(FontId::monospace(10.0))
                            .color(Color32::from_rgb(215, 224, 238))
                            .strong(),
                    )
                    .fill(Color32::from_rgb(40, 48, 62))
                    .min_size(egui::Vec2::new(20.0, 18.0)),
                )
                .on_hover_text("Hide Clip List panel (click right-edge tab to reopen)")
                .clicked()
            {
                actions.push(ClipListAction::HidePanel);
            }
            if project.clip_list.len() > 1 {
                let all_sel = state.selected_ids.len() == project.clip_list.len();
                if ui
                    .small_button(if all_sel { "1 Sel" } else { "All" })
                    .on_hover_text("Select all clips for bulk export / select single clip")
                    .clicked()
                {
                    if all_sel {
                        if let Some(id) = project.selected_clip_list_id.or_else(|| project.clip_list.first().map(|c| c.id)) {
                            state.select_only(id);
                        }
                    } else {
                        state.selected_ids = project.clip_list.iter().map(|c| c.id).collect();
                    }
                }
            }
            ui.label(
                RichText::new(if state.selected_ids.len() > 1 {
                    format!("({} sel / {})", state.selected_ids.len(), project.clip_list.len())
                } else {
                    format!("({})", project.clip_list.len())
                })
                .size(11.0)
                .color(Color32::from_rgb(130, 140, 155)),
            );
        });
    });

    ui.add_space(4.0);

    // Clip Toolbar
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let sel_tracks = project.active_selected_tracks();
        let multi_sel = sel_tracks.len() > 1;
        let sel_lbl = project.selected_tracks_label();
        if ui
            .small_button("Open (F11)")
            .on_hover_text("Import audio file(s) to Clip List (F11)")
            .clicked()
        {
            actions.push(ClipListAction::OpenFileToClipList);
        }
        let sel_btn_text = if multi_sel {
            format!("Sum {}→Clip (F9)", sel_lbl)
        } else {
            "Sel→Clip (F9)".to_string()
        };
        let sel_btn = egui::Button::new(
            RichText::new(sel_btn_text)
                .size(11.0)
                .color(if multi_sel {
                    Color32::BLACK
                } else {
                    Color32::from_rgb(236, 242, 250)
                })
                .strong(),
        )
        .small()
        .fill(if multi_sel {
            Color32::from_rgb(56, 189, 248)
        } else {
            Color32::from_rgb(41, 48, 61)
        });
        let sel_tip = if multi_sel {
            format!(
                "Sum selected tracks ({}) over selection → Clip List (F9)",
                sel_lbl
            )
        } else {
            "Copy Selection to Clip List (F9) • Select multiple tracks (drag vertically or check track boxes) to sum them!".to_string()
        };
        if ui.add(sel_btn).on_hover_text(sel_tip).clicked() {
            actions.push(ClipListAction::CopySelectionToClipList);
        }
        if ui
            .small_button(if multi_sel { "InvSum→Clip" } else { "Inv→Clip" })
            .on_hover_text(if multi_sel {
                format!(
                    "Sum Inverted Selection of {} → Clip List (Shift+F9)",
                    sel_lbl
                )
            } else {
                "Copy Inverted Selection to Clip List (Shift+F9)".to_string()
            })
            .clicked()
        {
            actions.push(ClipListAction::CopyInvertedToClipList);
        }
    });

    ui.add_space(3.0);

    // Clip Transport & Export buttons
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let sel_id = project.selected_clip_list_id;

        let play_btn = if is_preview_playing { "■ Stop" } else { "▶ Play" };
        if ui
            .add_enabled(sel_id.is_some() || is_preview_playing, egui::Button::new(play_btn).small())
            .on_hover_text(format!("Play/Stop Clip from Clip List ({}Space / Double-click)", MOD_ALT))
            .clicked()
        {
            if is_preview_playing {
                actions.push(ClipListAction::StopClipPreview);
            } else if let Some(id) = sel_id {
                actions.push(ClipListAction::PlayClip(id));
            }
        }

        if ui
            .add_enabled(sel_id.is_some(), egui::Button::new("→ Insert").small())
            .on_hover_text("Insert selected clip at Playhead on focused track")
            .clicked()
        {
            if let Some(id) = sel_id {
                actions.push(ClipListAction::InsertClipOnFocusedTrack(id));
            }
        }

        let multi_clips = state.selected_ids.len() > 1;
        let exp_lbl = if multi_clips {
            format!("Export ({})", state.selected_ids.len())
        } else {
            "Export (F12)".to_string()
        };
        let exp_btn = egui::Button::new(
            RichText::new(exp_lbl)
                .size(11.0)
                .color(if multi_clips {
                    Color32::BLACK
                } else {
                    Color32::from_rgb(236, 242, 250)
                })
                .strong(),
        )
        .small()
        .fill(if multi_clips {
            Color32::from_rgb(52, 211, 153)
        } else {
            Color32::from_rgb(41, 48, 61)
        });
        if ui
            .add_enabled(sel_id.is_some() || multi_clips, exp_btn)
            .on_hover_text(if multi_clips {
                "Bulk export all selected clips to a folder using their exact Clip List names (F12)".to_string()
            } else {
                format!(
                    "Save As WAV/MP3 from Clip List (F12) • Use checkboxes or {}Click to select multiple clips for bulk export",
                    MOD_PRIMARY
                )
            })
            .clicked()
        {
            if multi_clips {
                // Keep Clip List visual order
                let ordered: Vec<u64> = project
                    .clip_list
                    .iter()
                    .filter(|c| state.is_selected(c.id))
                    .map(|c| c.id)
                    .collect();
                actions.push(ClipListAction::BulkExportClips(ordered));
            } else if let Some(id) = sel_id {
                actions.push(ClipListAction::SaveSelectedClip(id));
            }
        }
    });

    ui.separator();

    // Sort headers
    ui.horizontal(|ui| {
        if ui.small_button("Name ↕").clicked() {
            state.sort_name_asc = !state.sort_name_asc;
            let asc = state.sort_name_asc;
            project.clip_list.sort_by(|a, b| {
                let ord = a.name.to_lowercase().cmp(&b.name.to_lowercase());
                if asc { ord } else { ord.reverse() }
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Length ↕").clicked() {
                state.sort_len_asc = !state.sort_len_asc;
                let asc = state.sort_len_asc;
                project.clip_list.sort_by(|a, b| {
                    let ord = a.buffer.len().cmp(&b.buffer.len());
                    if asc { ord } else { ord.reverse() }
                });
            }
        });
    });

    ui.add_space(2.0);

    if project.clip_list.is_empty() {
        ui.add_space(18.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Drop audio files here\n(WAV, MP3, MP2, AIFF, M4A, CAF, FLAC)\nor press F11 / F9")
                    .size(11.0)
                    .color(Color32::from_rgb(115, 125, 140)),
            );
        });
        return actions;
    }

    let sr = project.sample_rate;
    let items: Vec<(u64, String, u64, bool)> = project
        .clip_list
        .iter()
        .map(|c| (c.id, c.name.clone(), c.buffer.len(), c.buffer.is_stereo()))
        .collect();
    let item_ids: Vec<u64> = items.iter().map(|(id, _, _, _)| *id).collect();
    let mods = ui.input(|i| i.modifiers);

    egui::ScrollArea::vertical()
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            for (row_idx, (id, name, len_samples, is_stereo)) in items.into_iter().enumerate() {
                let is_primary = project.selected_clip_list_id == Some(id);
                let is_multi_sel = state.is_selected(id);
                let fill = if is_primary {
                    Color32::from_rgb(42, 66, 102)
                } else if is_multi_sel {
                    Color32::from_rgb(35, 58, 76)
                } else {
                    Color32::from_rgb(34, 41, 53)
                };
                let stroke = if is_primary {
                    Stroke::new(1.25_f32, Color32::from_rgb(110, 175, 250))
                } else if is_multi_sel {
                    Stroke::new(1.25_f32, Color32::from_rgb(52, 211, 153))
                } else {
                    Stroke::new(1.0_f32, Color32::from_rgb(56, 67, 86))
                };

                let mut chk_toggled = false;
                let frame_resp = egui::Frame::none()
                    .fill(fill)
                    .stroke(stroke)
                    .rounding(Rounding::same(3.0))
                    .inner_margin(egui::Margin::symmetric(6.0, 5.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if state.renaming_id == Some(id) {
                            let ed = ui.text_edit_singleline(&mut state.rename_buf);
                            ed.request_focus();
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) || ed.lost_focus() {
                                if !state.rename_buf.trim().is_empty() {
                                    if let Some(it) =
                                        project.clip_list.iter_mut().find(|c| c.id == id)
                                    {
                                        it.name = state.rename_buf.trim().to_string();
                                    }
                                }
                                state.renaming_id = None;
                            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                state.renaming_id = None;
                            }
                        } else {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                // One-click multi-select checkbox for fast bulk export (crisp vector checkmark — zero missing glyphs!)
                                let chk_btn = egui::Button::new("")
                                    .fill(if is_multi_sel {
                                        Color32::from_rgb(52, 211, 153)
                                    } else {
                                        Color32::from_rgb(26, 31, 40)
                                    })
                                    .min_size(egui::Vec2::new(15.0, 15.0));
                                let chk_resp = ui
                                    .add(chk_btn)
                                    .on_hover_text("Toggle clip selection for bulk export");
                                if is_multi_sel {
                                    let r = chk_resp.rect;
                                    let p1 = egui::Pos2::new(r.left() + r.width() * 0.22, r.top() + r.height() * 0.54);
                                    let p2 = egui::Pos2::new(r.left() + r.width() * 0.44, r.top() + r.height() * 0.76);
                                    let p3 = egui::Pos2::new(r.left() + r.width() * 0.80, r.top() + r.height() * 0.26);
                                    ui.painter().line_segment([p1, p2], Stroke::new(1.8_f32, Color32::BLACK));
                                    ui.painter().line_segment([p2, p3], Stroke::new(1.8_f32, Color32::BLACK));
                                }
                                if chk_resp.clicked() {
                                    chk_toggled = true;
                                }

                                ui.label(
                                    RichText::new(&name)
                                        .size(12.0)
                                        .color(Color32::from_rgb(232, 238, 245))
                                        .strong(),
                                );
                            });
                            ui.horizontal(|ui| {
                                let ch_lbl = if is_stereo { "ST" } else { "MO" };
                                ui.label(
                                    RichText::new(ch_lbl)
                                        .font(FontId::monospace(9.5))
                                        .color(Color32::from_rgb(135, 175, 215)),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format_timecode_full(len_samples, sr))
                                                .font(FontId::monospace(10.5))
                                                .color(Color32::from_rgb(155, 165, 180)),
                                        );
                                    },
                                );
                            });
                        }
                    });

                let interact = ui
                    .interact(
                        frame_resp.response.rect,
                        ui.id().with(("cliplist_row", id)),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_text(
                        "Double-click: Preview • Drag onto Tracks / STEREO OUT • Drag outside window to drop WAV into Jutel, Logic, Sound Forge, Finder/Explorer",
                    );

                if chk_toggled {
                    state.toggle(id);
                    project.selected_clip_list_id = Some(id);
                } else if interact.clicked() {
                    if mods.command || mods.ctrl {
                        state.toggle(id);
                        project.selected_clip_list_id = Some(id);
                    } else if mods.shift {
                        let anchor_idx = project
                            .selected_clip_list_id
                            .and_then(|aid| item_ids.iter().position(|&x| x == aid))
                            .unwrap_or(row_idx);
                        let (lo, hi) = if anchor_idx <= row_idx {
                            (anchor_idx, row_idx)
                        } else {
                            (row_idx, anchor_idx)
                        };
                        state.selected_ids = item_ids[lo..=hi].to_vec();
                        project.selected_clip_list_id = Some(id);
                    } else {
                        state.select_only(id);
                        project.selected_clip_list_id = Some(id);
                    }
                }
                if interact.double_clicked() {
                    state.select_only(id);
                    project.selected_clip_list_id = Some(id);
                    actions.push(ClipListAction::PlayClip(id));
                }
                if interact.drag_started() {
                    project.selected_clip_list_id = Some(id);
                    actions.push(ClipListAction::StartDragClip(id));
                }

                interact.context_menu(|ui| {
                    if ui
                        .button(format!("▶ Play Preview ({}Space)", MOD_ALT))
                        .clicked()
                    {
                        actions.push(ClipListAction::PlayClip(id));
                        ui.close_menu();
                    }
                    if ui.button("→ Insert at Playhead").clicked() {
                        actions.push(ClipListAction::InsertClipOnFocusedTrack(id));
                        ui.close_menu();
                    }
                    if ui.button("→ Insert at Track Beginning (00:00:00.00)").clicked() {
                        actions.push(ClipListAction::InsertClipAtTrackBeginning(id));
                        ui.close_menu();
                    }
                    if ui.button("→ Append to Track End").clicked() {
                        actions.push(ClipListAction::AppendClipToFocusedTrack(id));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Rename (F2)").clicked() {
                        state.renaming_id = Some(id);
                        state.rename_buf = name.clone();
                        ui.close_menu();
                    }
                    if state.selected_ids.len() > 1 {
                        if ui
                            .button(format!(
                                "Bulk Export {} Selected Clips... (F12)",
                                state.selected_ids.len()
                            ))
                            .clicked()
                        {
                            let ordered: Vec<u64> = project
                                .clip_list
                                .iter()
                                .filter(|c| state.is_selected(c.id))
                                .map(|c| c.id)
                                .collect();
                            actions.push(ClipListAction::BulkExportClips(ordered));
                            ui.close_menu();
                        }
                    }
                    if ui.button("Export This Clip... (F12)").clicked() {
                        actions.push(ClipListAction::SaveSelectedClip(id));
                        ui.close_menu();
                    }
                    ui.separator();
                    if state.selected_ids.len() > 1 {
                        if ui
                            .button(format!(
                                "Remove {} Selected from Clip List",
                                state.selected_ids.len()
                            ))
                            .clicked()
                        {
                            actions.push(ClipListAction::RemoveSelectedClips(
                                state.selected_ids.clone(),
                            ));
                            ui.close_menu();
                        }
                    }
                    if ui.button("Remove from Clip List").clicked() {
                        actions.push(ClipListAction::RemoveClip(id));
                        ui.close_menu();
                    }
                    if ui.button("Remove All Clips").clicked() {
                        actions.push(ClipListAction::RemoveAllClips);
                        ui.close_menu();
                    }
                });

                ui.add_space(3.0);
            }

            // Right-click on empty area below Clip List rows
            let rem = ui.available_size();
            if rem.y > 12.0 {
                let (_, bg_resp) =
                    ui.allocate_exact_size(egui::vec2(rem.x.max(10.0), rem.y), egui::Sense::click());
                bg_resp.context_menu(|ui| {
                    if state.selected_ids.len() > 1 {
                        if ui
                            .button(format!(
                                "Remove {} Selected from Clip List",
                                state.selected_ids.len()
                            ))
                            .clicked()
                        {
                            actions.push(ClipListAction::RemoveSelectedClips(
                                state.selected_ids.clone(),
                            ));
                            ui.close_menu();
                        }
                    }
                    if !project.clip_list.is_empty() {
                        if ui.button("Remove All Clips").clicked() {
                            actions.push(ClipListAction::RemoveAllClips);
                            ui.close_menu();
                        }
                    }
                });
            }
        });

    actions
}
