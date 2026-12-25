use egui::{Color32, Context, FontId, RichText, Rounding, Stroke, Ui};

// =============================================================================
// 1. OS-Specific Keyboard Shortcuts (Mac-only on macOS, Windows-only on Windows)
// =============================================================================

#[cfg(target_os = "macos")]
const SHORTCUT_SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Transport & Recording",
        &[
            ("Space", "Play / Stop (or Roll Record when R or T is Armed)"),
            ("Return", "Alternate Playhead: Start Marker ↔ 00:00:00 00"),
            ("P  /  Esc", "Pause  /  Stop & Disarm (Space also Stops)"),
            ("R  →  Space", "Arm Record at Playhead, then press Space to roll"),
            ("T  →  Space", "Arm Record from Next Marker (pre-roll punch-in), then Space"),
            ("Opt+R  /  Opt+M  /  Opt+S", "Arm  /  Mute  /  Solo Focused Track"),
            ("L  /  B / N", "Loop Playback (incl. Scrub)  /  Scrub -0.5× / +0.5×"),
            ("`  (Backtick)", "Toggle Follow Playhead (Catch / Scroll in Play)"),
            ("Cmd+G", "Go to Timecode..."),
        ],
    ),
    (
        "Broadcast Auditioning",
        &[
            ("1 / 2 / 3 / 4", "Play Selection / Over Selection / Before / After"),
            ("5 / 6  /  Cmd+J", "Play Start of Sel / Play End of Sel / Audition Jump"),
            ("F5 / F6  (or Cmd+] / Cmd+[)", "Audition Length T: +0.5s / -0.5s"),
        ],
    ),
    (
        "Cursors, Markers & Navigation",
        &[
            ("← / →", "Nudge Playhead 1 frame (24 ms, or 1 ms zoomed in)"),
            ("Shift+← / Shift+→", "Fast Nudge Playhead Left / Right (±0.50 s)"),
            ("Opt+Return (or [)  /  Cmd+Return (or ])", "Move Start / End Cursor to Playhead"),
            ("Opt+← / Opt+→", "Nudge Start Cursor Left / Right (1 frame)"),
            ("Cmd+← / Cmd+→", "Nudge End Cursor Left / Right (1 frame)"),
            ("Shift+Cmd+← / →  (or Shift+Home / End)", "Jump Playhead to Start / End Cursor"),
            ("Home / End", "Jump Playhead to Project Beginning / End"),
            ("Shift+Opt+← / →  (or Shift+PgUp / PgDn)", "Jump Playhead to Previous / Next Clip"),
            ("M  /  J / K", "Drop Live Marker  /  Previous Marker  /  Next Marker"),
            ("↑ / ↓  (Shift+↑ / Shift+↓)", "Horizontal Zoom In / Out — Coarse (Fine)"),
            ("X", "Toggle Waveform Zoom 1× (Default, -9 dB ref) ↔ 2×"),
        ],
    ),
    (
        "Editing, Clips & Automation",
        &[
            ("S", "Split Clip(s) at Playhead (syncs Clip Groups)"),
            ("Delete (or Cmd+Delete)", "Ripple Delete Selection (with micro-crossfade)"),
            ("Cmd+E  /  Cmd+T", "Erase to Silence  /  Crop Both"),
            ("Cmd+X  /  Cmd+C  /  Cmd+V", "Cut  /  Copy  /  Paste at Playhead (Audio or Automation)"),
            ("Cmd+Z  /  Shift+Cmd+Z", "Undo  /  Redo (up to 100 levels)"),
            ("Cmd+A  /  Shift+A", "Select All on Track  /  Select Current Clip"),
            ("Cmd+1 .. Cmd+5", "Insert Silence at Playhead (0.2 / 0.5 / 1 / 5 / 10 s)"),
            ("+ / -  (or Cmd+↑ / Cmd+↓)", "Selection Gain +1 dB / -1 dB (4-point automation)"),
            ("I  /  O", "Fade In  /  Fade Out on Selection"),
            ("Q", "Open Peak Normalize Dialog"),
            ("Double-Click / Opt+Click", "Add Dot ON Existing Line / Delete Automation Dot"),
            ("Ctrl+Click (on automation dot)", "Instantly Reset Volume Automation Dot to 0.0 dB"),
            ("Cmd+M", "Mute / Unmute Selected Clip (or Clip Group)"),
            ("FX Button (in clip header)", "Open Per-Clip Processing (Pan, EQ, CMP, DLY, RVB)"),
            ("Drag Clip Bottom Corners", "Non-destructive Clip Trim / Shrink-Resize (Start & End)"),
            ("Cmd + Drag (in waveform)", "Marquee Select Automation Dots (Cmd+C Copy / Right-Click Paste / Delete)"),
            ("Shift + Drag (on clip)", "Move Clip across tracks with LOCKED horizontal time position"),
            ("Opt + Drag (on clip)", "Duplicate Clip (or Clip Group) and drag anywhere"),
            ("Opt + Click (on clips)", "Multi-select clips across tracks → Group / Synced Move & Delete"),
            ("Right-Click Clip / Marker / Track", "Paste Automation, Clip FX, Reverse, L/R Mono Override, Groups, Delete Markers"),
            ("Drop File / Clip on STEREO OUT", "Create New Track & place audio at exact drop position"),
            ("Drag Clip Outside Window", "Export & Drag-Drop WAV directly into Jutel, Logic, Sound Forge, Finder"),
            ("Exit Modal: S / D / C", "Keyboard select Save / Don't Save / Cancel on unsaved quit"),
            ("Cmd + Shift + Drag (on clip)", "Shift Whole Track horizontally"),
            ("Click Clip Header", "Select Clip (or instant-slice if inside selection!)"),
            ("Drag Clip Top Corners / Fade Line", "Drag Clip Fade In/Out  /  Drag Up-Down to Bend Curve"),
            ("Double-Click VOL / PAN / OUT", "Reset Track Volume, Pan (Center), or Stereo Out to 0"),
            ("Drag Divider / Opt + Scroll", "Resize / Zoom Track Height (Double-click = Fit)"),
        ],
    ),
    (
        "Tracks, Clip List & Project",
        &[
            ("Opt+1 .. Opt+6", "Focus Track 1..6"),
            ("Shift+0  /  Shift+1 .. Shift+6", "Sync All Tracks  /  Toggle Sync on Track 1..6"),
            ("F8 (or Cmd+K)  /  Opt+M  /  Opt+S", "Snap On/Off  /  Mute Track  /  Solo Track"),
            ("F9 (or Shift+Cmd+C)", "Copy Selection (or Sum Selected Tracks) → Clip List"),
            ("Shift+F9 (or Opt+Cmd+C)", "Copy Inverted Selection → Clip List"),
            ("F11 (or Cmd+I)  /  F12 (or Shift+Cmd+E)", "Import to Clip List  /  Export from Clip List"),
            ("F2  /  Opt+Space", "Rename Selected Clip  /  Play-Stop Clip List Preview"),
            ("Cmd+N  /  Cmd+O  /  Cmd+S", "New Project  /  Open .tdaw/.obae Project  /  Save Project"),
            ("F1", "Show / Hide Keyboard Shortcuts"),
        ],
    ),
];

#[cfg(not(target_os = "macos"))]
const SHORTCUT_SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Transport & Recording",
        &[
            ("Space", "Play / Stop (or Roll Record when R or T is Armed)"),
            ("Enter", "Alternate Playhead: Start Marker ↔ 00:00:00 00"),
            ("P  /  Esc", "Pause  /  Stop & Disarm (Space also Stops)"),
            ("R  →  Space", "Arm Record at Playhead, then press Space to roll"),
            ("T  →  Space", "Arm Record from Next Marker (pre-roll punch-in), then Space"),
            ("Alt+R  /  Alt+M  /  Alt+S", "Arm  /  Mute  /  Solo Focused Track"),
            ("L  /  B / N", "Loop Playback (incl. Scrub)  /  Scrub -0.5× / +0.5×"),
            ("`  (Backtick)", "Toggle Follow Playhead (Catch / Scroll in Play)"),
            ("Ctrl+G", "Go to Timecode..."),
        ],
    ),
    (
        "Broadcast Auditioning",
        &[
            ("1 / 2 / 3 / 4", "Play Selection / Over Selection / Before / After"),
            ("5 / 6  /  Ctrl+J", "Play Start of Sel / Play End of Sel / Audition Jump"),
            ("F5 / F6  (or Ctrl+] / Ctrl+[)", "Audition Length T: +0.5s / -0.5s"),
        ],
    ),
    (
        "Cursors, Markers & Navigation",
        &[
            ("← / →", "Nudge Playhead 1 frame (24 ms, or 1 ms zoomed in)"),
            ("Shift+← / Shift+→", "Fast Nudge Playhead Left / Right (±0.50 s)"),
            ("Ctrl+Enter (or [)  /  Alt+Enter (or ])", "Move Start / End Cursor to Playhead"),
            ("Ctrl+← / Ctrl+→", "Nudge Start Cursor Left / Right (1 frame)"),
            ("Alt+← / Alt+→", "Nudge End Cursor Left / Right (1 frame)"),
            ("Shift+Ctrl+← / →  (or Shift+Home / End)", "Jump Playhead to Start / End Cursor"),
            ("Home / End", "Jump Playhead to Project Beginning / End"),
            ("Shift+Alt+← / →  (or Shift+PgUp / PgDn)", "Jump Playhead to Previous / Next Clip"),
            ("M  /  J / K", "Drop Live Marker  /  Previous Marker  /  Next Marker"),
            ("↑ / ↓  (Shift+↑ / Shift+↓)", "Horizontal Zoom In / Out — Coarse (Fine)"),
            ("X", "Toggle Waveform Zoom 1× (Default, -9 dB ref) ↔ 2×"),
        ],
    ),
    (
        "Editing, Clips & Automation",
        &[
            ("S", "Split Clip(s) at Playhead (syncs Clip Groups)"),
            ("Backspace / Delete", "Ripple Delete Selection (with micro-crossfade)"),
            ("Ctrl+E  /  Ctrl+T", "Erase to Silence  /  Crop Both"),
            ("Ctrl+X  /  Ctrl+C  /  Ctrl+V", "Cut  /  Copy  /  Paste at Playhead (Audio or Automation)"),
            ("Ctrl+Z  /  Shift+Ctrl+Z", "Undo  /  Redo (up to 100 levels)"),
            ("Ctrl+A  /  Shift+A", "Select All on Track  /  Select Current Clip"),
            ("Ctrl+1 .. Ctrl+5", "Insert Silence at Playhead (0.2 / 0.5 / 1 / 5 / 10 s)"),
            ("+ / -  (or Ctrl+↑ / Ctrl+↓)", "Selection Gain +1 dB / -1 dB (4-point automation)"),
            ("I  /  O", "Fade In  /  Fade Out on Selection"),
            ("Q", "Open Peak Normalize Dialog"),
            ("Double-Click / Alt+Click", "Add Dot ON Existing Line / Delete Automation Dot"),
            ("Ctrl+Click (on automation dot)", "Instantly Reset Volume Automation Dot to 0.0 dB"),
            ("Ctrl+M", "Mute / Unmute Selected Clip (or Clip Group)"),
            ("FX Button (in clip header)", "Open Per-Clip Processing (Pan, EQ, CMP, DLY, RVB)"),
            ("Drag Clip Bottom Corners", "Non-destructive Clip Trim / Shrink-Resize (Start & End)"),
            ("Ctrl + Drag (in waveform)", "Marquee Select Automation Dots (Ctrl+C Copy / Right-Click Paste / Del)"),
            ("Shift + Drag (on clip)", "Move Clip across tracks with LOCKED horizontal time position"),
            ("Alt + Drag (on clip)", "Duplicate Clip (or Clip Group) and drag anywhere"),
            ("Alt + Click (on clips)", "Multi-select clips across tracks → Group / Synced Move & Delete"),
            ("Right-Click Clip / Marker", "Clip FX, Reverse to Clip List, L/R Mono Override, Groups, Delete Markers"),
            ("Drop File / Clip on STEREO OUT", "Create New Track & place audio at exact drop position"),
            ("Drag Clip Outside Window", "Export & Drag-Drop WAV directly into Jutel, Logic, Sound Forge, Finder"),
            ("Exit Modal: S / D / C", "Keyboard select Save / Don't Save / Cancel on unsaved quit"),
            ("Ctrl + Shift + Drag (on clip)", "Shift Whole Track horizontally"),
            ("Click Clip Header", "Select Clip (or instant-slice if inside selection!)"),
            ("Drag Clip Top Corners / Fade Line", "Drag Clip Fade In/Out  /  Drag Up-Down to Bend Curve"),
            ("Double-Click VOL / PAN / OUT", "Reset Track Volume, Pan (Center), or Stereo Out to 0"),
            ("Drag Divider / Alt + Scroll", "Resize / Zoom Track Height (Double-click = Fit)"),
        ],
    ),
    (
        "Tracks, Clip List & Project",
        &[
            ("Alt+1 .. Alt+6", "Focus Track 1..6"),
            ("Shift+0  /  Shift+1 .. Shift+6", "Sync All Tracks  /  Toggle Sync on Track 1..6"),
            ("F8 (or Ctrl+K)  /  Alt+M  /  Alt+S", "Snap On/Off  /  Mute Track  /  Solo Track"),
            ("F9 (or Shift+Ctrl+C)", "Copy Selection (or Sum Selected Tracks) → Clip List"),
            ("Shift+F9 (or Alt+Ctrl+C)", "Copy Inverted Selection → Clip List"),
            ("F11 (or Ctrl+I)  /  F12 (or Shift+Ctrl+E)", "Import to Clip List  /  Export from Clip List"),
            ("F2  /  Alt+Space", "Rename Selected Clip  /  Play-Stop Clip List Preview"),
            ("Ctrl+N  /  Ctrl+O  /  Ctrl+S", "New Project  /  Open .tdaw/.obae Project  /  Save Project"),
            ("F1", "Show / Hide Keyboard Shortcuts"),
        ],
    ),
];

pub fn draw_shortcuts_window(ctx: &Context, open: &mut bool) {
    let os_tag = if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Linux"
    };
    egui::Window::new(format!("TinyDAW — Keyboard Shortcuts ({})", os_tag))
        .open(open)
        .default_width(600.0)
        .default_height(520.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(500.0).show(ui, |ui| {
                for (sec_idx, (section_title, rows)) in SHORTCUT_SECTIONS.iter().enumerate() {
                    if sec_idx > 0 {
                        ui.add_space(8.0);
                    }
                    ui.label(
                        RichText::new(*section_title)
                            .size(12.5)
                            .color(Color32::from_rgb(110, 210, 255))
                            .strong(),
                    );
                    ui.add_space(2.0);
                    egui::Grid::new(("obae_sc_grid", sec_idx))
                        .striped(true)
                        .min_col_width(195.0)
                        .show(ui, |ui| {
                            for (k, desc) in *rows {
                                ui.label(
                                    RichText::new(*k)
                                        .font(FontId::monospace(11.0))
                                        .color(Color32::from_rgb(245, 210, 75))
                                        .strong(),
                                );
                                ui.label(
                                    RichText::new(*desc)
                                        .color(Color32::from_rgb(230, 236, 246)),
                                );
                                ui.end_row();
                            }
                        });
                }
            });
        });
}

// =============================================================================
// 2. Complete In-App English User Guide (Help → TinyDAW User Guide)
// =============================================================================

const GUIDE_SECTIONS: &[&str] = &[
    "1. Interface Overview",
    "2. Audio & Loopback Record",
    "3. Transport & Audition",
    "4. Recording & Punch-In",
    "5. Timeline & Fast Editing",
    "6. Automation & Fades",
    "7. Track, Clip & Master DSP",
    "8. Clip List & Backup",
    "9. Projects & Settings",
    "10. Keyboard Shortcuts",
];

fn guide_h1(ui: &mut Ui, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(15.5)
                .color(Color32::from_rgb(245, 248, 255))
                .strong(),
        )
        .wrap(),
    );
    ui.separator();
    ui.add_space(3.0);
}

fn guide_h2(ui: &mut Ui, text: &str) {
    ui.add_space(7.0);
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(13.0)
                .color(Color32::from_rgb(110, 215, 255))
                .strong(),
        )
        .wrap(),
    );
    ui.add_space(2.0);
}

fn guide_p(ui: &mut Ui, text: &str) {
    ui.add(
        egui::Label::new(RichText::new(text).color(Color32::from_rgb(224, 231, 242))).wrap(),
    );
    ui.add_space(4.0);
}

fn guide_bullet(ui: &mut Ui, lead: &str, body: &str) {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        "• ",
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.5),
            color: Color32::from_rgb(245, 210, 75),
            ..Default::default()
        },
    );
    job.append(
        lead,
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.5),
            color: Color32::from_rgb(245, 210, 75),
            ..Default::default()
        },
    );
    job.append(
        " ",
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.5),
            color: Color32::from_rgb(222, 230, 242),
            ..Default::default()
        },
    );
    job.append(
        body,
        0.0,
        egui::TextFormat {
            font_id: FontId::proportional(12.5),
            color: Color32::from_rgb(222, 230, 242),
            ..Default::default()
        },
    );
    ui.add(egui::Label::new(job).wrap());
    ui.add_space(3.0);
}

fn guide_tip(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    egui::Frame::none()
        .fill(Color32::from_rgb(30, 42, 58))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(65, 110, 155)))
        .rounding(Rounding::same(5.0))
        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(format!("TIP: {}", text))
                        .size(11.5)
                        .color(Color32::from_rgb(185, 225, 255)),
                )
                .wrap(),
            );
        });
    ui.add_space(4.0);
}

pub fn draw_user_guide_window(ctx: &Context, open: &mut bool, active_section: &mut usize) {
    let is_mac = cfg!(target_os = "macos");
    let cmd = if is_mac { "Cmd+" } else { "Ctrl+" };
    let opt = if is_mac { "Opt+" } else { "Alt+" };
    let shf = "Shift+";
    let ret = if is_mac { "Return" } else { "Enter" };
    let del = if is_mac { "Delete" } else { "Del" };
    let start_key = if is_mac { "Opt+Return" } else { "Ctrl+Enter" };
    let end_key = if is_mac { "Cmd+Return" } else { "Alt+Enter" };

    egui::Window::new("TinyDAW  •  User Guide")
        .open(open)
        .default_width(780.0)
        .default_height(540.0)
        .min_width(620.0)
        .min_height(400.0)
        .show(ctx, |ui| {
            let total_w = ui.available_width().max(600.0);
            let total_h = ui.available_height().max(360.0);
            let sidebar_w = 178.0;
            let content_w = (total_w - sidebar_w - 22.0).max(360.0);

            ui.horizontal_top(|ui| {
                // Left sidebar: Table of Contents
                ui.allocate_ui_with_layout(
                    egui::vec2(sidebar_w, total_h),
                    egui::Layout::top_down_justified(egui::Align::LEFT),
                    |ui| {
                        ui.label(
                            RichText::new("CONTENTS")
                                .font(FontId::monospace(10.5))
                                .color(Color32::from_rgb(155, 170, 192))
                                .strong(),
                        );
                        ui.add_space(4.0);
                        for (idx, title) in GUIDE_SECTIONS.iter().enumerate() {
                            let selected = *active_section == idx;
                            let btn = egui::Button::new(
                                RichText::new(*title)
                                    .size(11.5)
                                    .color(if selected {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(205, 215, 230)
                                    })
                                    .strong(),
                            )
                            .fill(if selected {
                                Color32::from_rgb(36, 104, 176)
                            } else {
                                Color32::from_rgb(33, 39, 50)
                            });
                            if ui.add(btn).clicked() {
                                *active_section = idx;
                            }
                        }
                    },
                );

                ui.separator();

                // Right content area: Strictly bounded vertical column with clean word-wrapping!
                ui.allocate_ui_with_layout(
                    egui::vec2(content_w, total_h),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_width(content_w);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        egui::ScrollArea::vertical()
                            .id_salt(("obae_guide_scroll", *active_section))
                            .max_width(content_w)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width((content_w - 16.0).max(260.0));
                                match *active_section {
                            0 => {
                                guide_h1(ui, "1. Introduction & Interface Overview");
                                guide_p(
                                    ui,
                                    "TinyDAW is a standalone, cross-platform multi-track audio workstation designed for radio journalism, studio production, and ultra-fast voice editing on macOS and Windows.",
                                );
                                guide_h2(ui, "Main Workspace Areas");
                                guide_bullet(
                                    ui,
                                    "Control Deck & Menu Bar (Top):",
                                    "Houses the authentic three-cursor Time Clocks (Yellow START, Green LENGTH, Red END, Large White PLAYHEAD), transport controls, ARM REC (R) / ARM MARKER (T), Overwrite/Insert record modes, live markers, quick edit tools, SNAP, SYNC ALL, ▶| FOLLOW (`), Zoom, + / - Track buttons, and a quick Aa UI Scale (100%–150%) accessibility menu in the top-right bar.",
                                );
                                guide_bullet(
                                    ui,
                                    "Timeline & Dynamic 1–16 Tracks + Stereo Out (Center):",
                                    "Starts with 2 tracks and expands up to 16 tracks + Stereo Out. Includes the Time Ruler with draggable S/E/Playhead handles, Markers lane, crisp peak-accurate waveforms, Logic-style per-clip corner fades & bendable fade curves, Pro Tools-style volume automation, and a full-project bottom Minimap.",
                                );
                                guide_bullet(
                                    ui,
                                    "Track Headers & STEREO OUT Strip (Left):",
                                    "Per-track multi-select checkbox, inline track rename (double-click), EQ / CMP / SLM row, R/M/S/SYNC toggles, MO/ST & Input / PC Loopback selector, volume fader, and RVB (Reverb) / DLY (Delay) buttons below the fader. Fixed STEREO OUT master bus sits bottom-left with Master Volume, EQ, Comp, and Broadcast Limiter.",
                                );
                                guide_bullet(
                                    ui,
                                    "Unified PPM Meter & Clip List (Right):",
                                    "A 1980s 7-segment peak readout + vertical -60..+6 dB PPM bar meter that automatically switches between OUT (unclamped pre-DAC mix bus) and IN (whenever any track is armed), paired with the Clip List staging bin.",
                                );
                                guide_bullet(
                                    ui,
                                    "Status Bar (Bottom):",
                                    "Displays live status messages, a centered progress bar for background renders/exports, active selection summary, record mode, micro-crossfade length, and total project duration.",
                                );
                            }
                            1 => {
                                guide_h1(ui, "2. Audio Setup, Drivers & Loopback Record (Stereo)");
                                guide_h2(ui, "Selecting Studio Audio Interfaces");
                                guide_p(
                                    ui,
                                    "Open Audio / Session → Audio Devices & Drivers... to choose your Output and Input devices (CoreAudio on macOS, WASAPI on Windows). Session sample rate can be set to 44100, 48000 (broadcast standard), or 96000 Hz.",
                                );
                                guide_bullet(
                                    ui,
                                    "On-Demand Hardware Input (Zero Mixer Feedback):",
                                    "TinyDAW only opens your hardware audio interface's Capture stream while at least one hardware-routed track is armed (R). Disarming all tracks immediately closes the Capture stream — preventing hardware pass-through feedback on broadcast consoles (e.g., Lawo + Digigram) while editing or playing back.",
                                );
                                guide_bullet(
                                    ui,
                                    "Software Input Monitoring:",
                                    "Off by default for zero-latency console/hardware monitoring. Enable in Audio Devices only if monitoring live microphone input directly through TinyDAW.",
                                );
                                guide_h2(ui, "Loopback record (stereo) — Excludes TinyDAW's Own Playback");
                                guide_p(
                                    ui,
                                    "At the top of every track's Input dropdown, choose Loopback record (stereo) to digitally record all audio playing on your computer (browsers, MP3 players, Zoom/VoIP) without external virtual cables and without recording TinyDAW's own playback.",
                                );
                                guide_bullet(
                                    ui,
                                    "Automatic Stereo:",
                                    "Selecting Loopback record (stereo) immediately switches the track to Stereo (ST).",
                                );
                                guide_bullet(
                                    ui,
                                    "Zero Console Loop:",
                                    "When only Loopback record (stereo) tracks are armed, TinyDAW keeps the hardware interface input completely closed — so you can keep your PC fader raised on the console with zero feedback.",
                                );
                                guide_tip(
                                    ui,
                                    if is_mac {
                                        "On macOS 14.2+, the first time you arm a PC Loopback track, macOS will request System Audio Recording permission once."
                                    } else {
                                        "On Windows 10 (Build 20348+) and Windows 11, TinyDAW uses native WASAPI Process Loopback to exclude its own audio automatically."
                                    },
                                );
                            }
                            2 => {
                                guide_h1(ui, "3. Transport, Cursors & Broadcast Auditioning");
                                guide_h2(ui, "Three-Cursor Broadcast Workflow");
                                guide_bullet(ui, "Playhead (White):", "Active playback and recording position.");
                                guide_bullet(
                                    ui,
                                    "Start (Yellow S) & End (Red E):",
                                    "Selection bounds used by Ripple Delete, Erase, Crop, Fades, Gain, Loop, Audition keys, and Clip List renders.",
                                );
                                guide_h2(ui, "Transport & Fast Navigation");
                                guide_bullet(ui, "Space:", "Play / Stop (or roll recording if R or T is armed).");
                                guide_bullet(
                                    ui,
                                    &format!("{}:", ret),
                                    "Alternates Playhead between Selection Start (S) and 00:00:00 00.",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("← / →  and  {}← / {}→:", shf, shf),
                                    "Nudge Playhead by 1 frame (24 ms) or Fast Nudge by ±0.50 s (±0.10 s when deeply zoomed).",
                                );
                                guide_bullet(
                                    ui,
                                    "L  /  B / N:",
                                    "Toggle dynamic Loop (updates live as you drag S/E, also works in Scrub)  /  Scrub backward -0.5× or forward +0.5×.",
                                );
                                guide_bullet(
                                    ui,
                                    "`  (Follow Playhead / ▶| FOLLOW):",
                                    "Toggle Logic-style Follow Playhead. When ON, the timeline rolls smoothly with the playhead near the right edge. Scrolling horizontally or dragging the Minimap automatically pauses Follow so you can inspect earlier audio or edit automation freely; press ` (or click ▶| FOLLOW) to snap straight back to the live playhead!",
                                );
                                guide_h2(ui, "Broadcast Audition Keys (1–6)");
                                guide_p(
                                    ui,
                                    "Adjust audition length T (default 2.0 s) with F5 / F6 in 0.5 s steps:",
                                );
                                guide_bullet(ui, "1 — Play Selection:", "Plays S → E.");
                                guide_bullet(
                                    ui,
                                    "2 — Play Over Selection:",
                                    "Plays S-T → S, micro-crossfades over the selection, and continues E → E+T so you can hear a cut before deleting!",
                                );
                                guide_bullet(ui, "3 / 4 — Before / After:", "Plays S-T → S or E → E+T.");
                                guide_bullet(
                                    ui,
                                    "5 / 6 — Start / End of Selection:",
                                    "Plays S → S+T or E-T → E.",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("{}J — Audition Jump:", cmd),
                                    "Starts continuous playback T seconds before S.",
                                );
                            }
                            3 => {
                                guide_h1(ui, "4. Multi-Track Recording & Punch-In from Marker");
                                guide_bullet(
                                    ui,
                                    "1. Route & Arm Tracks:",
                                    &format!(
                                        "Pick MO/ST and hardware channel or PC Loopback on 1 to 16 tracks, then click R (or press {}R). The PPM meter switches to IN.",
                                        opt
                                    ),
                                );
                                guide_bullet(
                                    ui,
                                    "2. Choose Record Mode:",
                                    "OVERWRITE replaces audio under the recording; INSERT pushes existing audio to the right.",
                                );
                                guide_bullet(
                                    ui,
                                    "3. Two-Step Safety Roll (R → Space):",
                                    "Press R (or click ● ARM REC) to arm transport recording at the Playhead, then press Space to start recording.",
                                );
                                guide_bullet(
                                    ui,
                                    "4. Punch-In from Next Marker (T → Space):",
                                    "Drop a marker with M at the punch-in point, place Playhead earlier, press T (● ARM MARKER), then Space. TinyDAW plays pre-roll audio and punches into record seamlessly at the marker.",
                                );
                                guide_bullet(
                                    ui,
                                    "5. Browse & Edit While Recording (` Follow Playhead):",
                                    "While recording, scroll back or click the Minimap to inspect earlier waveforms or tweak volume automation on another track — Follow Playhead pauses automatically and your live recording playhead is never disturbed. Press ` (or click ▶| FOLLOW) to snap back to the live red recording waveform!",
                                );
                                guide_bullet(
                                    ui,
                                    "6. Stop & Commit (Broadcast Safety Lock):",
                                    "Press Space (or click ■ Stop) to finish and commit all simultaneously recorded tracks in a single Undo step. All other playback/audition keys (1–6, B/N, P, S, Esc, Clip List preview) are locked out while recording so an accidental keypress can never interrupt a live take.",
                                );
                            }
                            4 => {
                                guide_h1(ui, "5. Timeline Navigation, Selection & Fast Editing");
                                guide_h2(ui, "Selecting Audio & Multi-Track Selection");
                                guide_bullet(
                                    ui,
                                    "Drag on Timeline:",
                                    "Click-drag horizontally to set S and E; drag vertically across tracks to multi-select tracks for summing (F9) or bulk track removal.",
                                );
                                guide_bullet(
                                    ui,
                                    "Quick Cursors:",
                                    &format!(
                                        "Press {} (or [) to snap Start to Playhead, {} (or ]) to snap End to Playhead, or drag S/E handles on the ruler.",
                                        start_key, end_key
                                    ),
                                );
                                guide_h2(ui, "Instant Slice & Clip Moving");
                                guide_bullet(
                                    ui,
                                    "Instant Slice-on-Click / Drag:",
                                    "With a selection active inside a clip, click or drag the clip's top header bar inside the selection to split it into Left | Selected | Right in one Undo step — and keep dragging smoothly across any track while holding the mouse button!",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("{}Drag (Vertical-Locked Move)  /  {}{}Drag:", shf, cmd, shf),
                                    "Hold Shift while dragging a clip (or Clip Group) to another track to keep its EXACT horizontal timeline position locked! Cmd/Ctrl+Shift+Drag shifts the entire track horizontally.",
                                );
                                guide_bullet(
                                    ui,
                                    "Direct Audio Import & Drop onto STEREO OUT:",
                                    "Drop any audio file onto a track (or right-click any track position → Import Audio File Here...) to insert it directly at that timestamp AND automatically add it to the Clip List. Drop an OS audio file or Clip List item onto the bottom STEREO OUT strip to create a brand-new track at that exact drop position!",
                                );
                                guide_bullet(
                                    ui,
                                    "Clip Reverse & Instant Left/Right Mono Override:",
                                    "Right-click any clip → Clip Actions for Export Reversed to Clip List (creates a reversed copy in the Clip List) or LEFT MONO Override / RIGHT MONO Override (immediately converts the clip in-place to dual-mono L→L+R or R→L+R, fully undoable).",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("{}Drag (Duplicate & Move):", opt),
                                    "Hold Option (macOS) / Alt (Windows) and drag any clip (or Clip Group) to immediately duplicate it and drag the copy anywhere across tracks in one Undo step.",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("Clip Groups ({}Click + Right-Click):", opt),
                                    "Hold Option (macOS) / Alt (Windows) and click multiple clips across one or more tracks, then right-click → Group Selected Clips (or click Grp(N)) to lock them together with a [G#] badge for synchronized moving, deleting, and duplicating. Right-click any grouped clip for Remove from Clip Group, Ungroup All, or Delete Clip Group.",
                                );
                                guide_bullet(
                                    ui,
                                    "Auto-Match Overlap X-Fade:",
                                    "Overlapping two clips on the same track automatically crossfades across the exact overlap length (configurable in Audio / Session → X-Fade: Auto-Match Overlap Length or 0–2000 ms fixed).",
                                );
                                guide_bullet(
                                    ui,
                                    "Delete All Markers:",
                                    "Right-click any marker tag (or the markers lane) and choose Delete All Markers to clear all markers in one Undo step.",
                                );
                                guide_bullet(
                                    ui,
                                    "Workspace Controls:",
                                    "Double-click any Track VOL or STEREO OUT slider/readout to reset to 0.0 dB. Click ▼/▶ on STEREO OUT to minimize it to a single row, and click ▶ on the Clip List header to hide it to the right edge (click ◀ CLIPS to reopen).",
                                );
                                guide_h2(ui, "Fast Broadcast Edits");
                                guide_bullet(
                                    ui,
                                    &format!("Ripple Delete ({}):", del),
                                    "Cuts out the selection and closes the gap with a click-free micro-crossfade (2–30 ms). Respects SYNC track locks.",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("Erase ({}E)  /  Crop Both ({}T):", cmd, cmd),
                                    "Silences selection without shifting  /  Trims everything outside S–E.",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("Insert Silence ({}1..{}5):", cmd, cmd),
                                    "Inserts 0.2s, 0.5s, 1s, 5s, or 10s of silence at Playhead.",
                                );
                                guide_bullet(
                                    ui,
                                    "Peak Normalize (Q):",
                                    "Press Q (or click Norm) to normalize the selection (or full focused track) to -1, -3, -6, -9 dB, or custom dBFS.",
                                );
                            }
                            5 => {
                                guide_h1(ui, "6. Volume Automation & Fades");
                                guide_p(
                                    ui,
                                    "Every track has a non-destructive Pro Tools-style volume automation curve (-∞ to +12 dB) drawn directly over the waveform:",
                                );
                                guide_bullet(ui, "Add Breakpoint:", "Double-click on the automation line.");
                                guide_bullet(
                                    ui,
                                    "Delete Breakpoint:",
                                    &format!("Double-click any dot, or {}Click on a dot.", opt),
                                );
                                guide_bullet(
                                    ui,
                                    &format!("Marquee Multi-Select ({}Drag):", cmd),
                                    &format!(
                                        "Box-select multiple automation dots to drag them together as a group, or press {} to delete all selected points. Dragging any dot (or group) stops cleanly at adjacent breakpoints without crossing over.",
                                        del
                                    ),
                                );
                                guide_bullet(
                                    ui,
                                    &format!("Selection Gain (+ / - or {}↑ / {}↓):", cmd, cmd),
                                    "Raises or lowers the selected range by 1 dB using clean 4-point ramps.",
                                );
                                guide_bullet(
                                    ui,
                                    "Fade In (I) / Fade Out (O):",
                                    "Applies smooth broadcast volume automation fade ramps across the active selection.",
                                );
                                guide_h2(ui, "Logic-Style Per-Clip Corner Fades & Curves");
                                guide_bullet(
                                    ui,
                                    "Corner Fade Handles (Top-Left & Top-Right):",
                                    "Every clip displays visible corner handles right below its header bar. Drag the top-left corner right to create a Fade In, or drag the top-right corner left to create a Fade Out. Double-click a corner handle to clear the fade.",
                                );
                                guide_bullet(
                                    ui,
                                    "Bendable Fade Curve (Linear ↔ Concave ↔ Convex):",
                                    "Click and drag UP or DOWN on any fade line to bend it into a smooth convex (fast-in) or concave (exponential) arc. Double-click the fade line to snap it back to a straight linear ramp.",
                                );
                                guide_h2(ui, "Accessibility / Low-Vision UI Scale (Aa 100%–150%)");
                                guide_p(
                                    ui,
                                    "Use View → UI Scale / Low Vision (or the quick Aa button in the top-right menu bar) to scale the entire interface cleanly to 115%, 125% (Recommended for Low Vision), 140%, or 150%. Your preferred scale is saved automatically across restarts.",
                                );
                            }
                            6 => {
                                guide_h1(ui, "7. Per-Clip FX, Track DSP & Stereo Out Master Bus");
                                guide_h2(ui, "Clip-Based Processing (Header FX Button on Every Clip)");
                                guide_bullet(
                                    ui,
                                    "Per-Clip FX (Pan, 4-Band EQ, CMP, DLY, RVB):",
                                    "Click the FX button in any clip's header bar (or right-click → Clip FX...) to apply independent Pan, 4-Band EQ, Compressor (1:2.4), Stereo Delay, and Stereo Reverb to that single clip. Whenever any Clip FX is active, the FX button glows amber-gold so processed clips stand out immediately on the timeline. Clip FX runs identically in real-time playback and offline renders and saves inside your project.",
                                );
                                guide_h2(ui, "Per-Track Processing (Header EQ, CMP, SLM & LIM Buttons)");
                                guide_bullet(
                                    ui,
                                    "4-Band Broadcast EQ (EQ):",
                                    "100 Hz Low Shelf, 600 Hz Lo-Mid Bell, 3.5 kHz Hi-Mid Bell, and 15.0 kHz High Shelf (±12 dB per band) with Active toggle & right-click quick bypass.",
                                );
                                guide_bullet(
                                    ui,
                                    "One-Knob Compressor (CMP):",
                                    "Broadcast-tuned 1:2.4 compressor (10 ms attack, 200 ms release) with live Gain Reduction readout.",
                                );
                                guide_bullet(
                                    ui,
                                    "Soft Limiter / Field Rescue (SLM):",
                                    "Engineered specifically for wild field recordings with sudden spikes and uneven speech dynamics. Click SLM to instantly tame stray peaks and lift quiet voice passages cleanly (Light / Field Voice / Heavy Rescue presets), or click 'Bake SLM to Track' to flatten the waveform on the timeline before hitting Q to Peak Normalize for broadcast.",
                                );
                                guide_bullet(
                                    ui,
                                    "Stereo Reverb (RVB — below Volume fader):",
                                    "Broadcast stereo reverb with Short / Long type selector, Wet/Dry rotary knob, and Reverb Time (0.2–6.0 s). Right-click RVB to quick-bypass.",
                                );
                                guide_bullet(
                                    ui,
                                    "Stereo Delay (DLY — below Volume fader):",
                                    "Smooth stereo echo with Wet/Dry rotary knob and Delay Time (20–1500 ms). Right-click DLY to quick-bypass.",
                                );
                                guide_h2(ui, "Fixed STEREO OUT Master Bus (Bottom-Left)");
                                guide_p(
                                    ui,
                                    "All STEREO OUT processing runs identically in real-time playback AND offline Clip List / Mixdown exports, and is saved inside your .tdaw/.obae project:",
                                );
                                guide_bullet(ui, "Master Volume:", "Output bus gain (-∞ to +12 dB).");
                                guide_bullet(ui, "Master EQ & CMP:", "Full-mix 3-band EQ and 1:2.4 glue compressor.");
                                guide_bullet(
                                    ui,
                                    "Broadcast Brickwall Limiter (LIM):",
                                    "Adjustable Drive, Ceiling (with -1 / -3 / -9 dB broadcast presets), Release, and live GR meter.",
                                );
                            }
                            7 => {
                                guide_h1(ui, "8. Clip List, Bulk Export & Automatic Backup");
                                guide_h2(ui, "Clip List Workflow");
                                guide_bullet(
                                    ui,
                                    "F9 — Sel→Clip / Sum→Clip:",
                                    "Renders the selection (with full DSP & automation) to the Clip List in the background. When multiple tracks are selected, F9 sums them together!",
                                );
                                guide_bullet(
                                    ui,
                                    &format!("{}F9 — Inv→Clip:", shf),
                                    "Renders everything outside the selection seamlessly spliced together.",
                                );
                                guide_bullet(
                                    ui,
                                    "Make Mono → Clip List:",
                                    "Right-click a track header or clip → Make Mono From (Left / Right / Both Mix).",
                                );
                                guide_bullet(
                                    ui,
                                    "Preview, Rename & Insert:",
                                    &format!(
                                        "Double-click or press {}Space to preview, F2 to rename, or drag any clip onto a track.",
                                        opt
                                    ),
                                );
                                guide_h2(ui, "Single & Bulk Export (F12)");
                                guide_p(
                                    ui,
                                    "Export WAV (16/24-bit PCM or 32-bit float at 44.1/48/96 kHz), MP3 (128–320 kbps CBR), plus AIFF/M4A/CAF on macOS. Select multiple clips via checkboxes or All to Bulk Export every clip into one folder using its exact Clip List name.",
                                );
                                guide_h2(ui, "Automatic Clip List Backup (File → Clip List Backup)");
                                guide_p(
                                    ui,
                                    "When enabled in the File menu, TinyDAW automatically creates a BACKUP/<d-m-y>/ folder right next to the TinyDAW application and saves a fast 96 kbps MP3 backup with a random filename for every clip exported to the Clip List (F9, Shift+F9, Reverse, Make Mono).",
                                );
                            }
                            8 => {
                                guide_h1(ui, "9. Projects (.tdaw / .obae) & Software Settings");
                                guide_bullet(
                                    ui,
                                    &format!("Save / Save As ({}S):", cmd),
                                    "Saving e.g. MorningShow.tdaw automatically creates a dedicated parent folder MorningShow/ containing MorningShow/MorningShow.tdaw and lossless 24-bit WAV assets inside MorningShow/media/.",
                                );
                                guide_bullet(
                                    ui,
                                    "Re-Saving:",
                                    &format!(
                                        "Pressing {}S again overwrites MorningShow/MorningShow.tdaw directly without creating duplicate nested folders.",
                                        cmd
                                    ),
                                );
                                guide_bullet(
                                    ui,
                                    &format!("Open Project ({}O):", cmd),
                                    "Select any .tdaw or legacy .obae project file directly (also compatible with legacy project.json folders).",
                                );
                                guide_bullet(
                                    ui,
                                    "Save / Load Software Settings (File Menu):",
                                    "Save or load all TinyDAW software preferences (audio devices, input monitor, sample rate, audition length, X-Fade, record mode, snap, loop, normalize target, UI scale, view toggles, Clip List Backup, export options) as a portable JSON file — without saving projects or audio files.",
                                );
                                guide_bullet(
                                    ui,
                                    "Automatic Crash Recovery (Restore Project & Audio):",
                                    "TinyDAW periodically saves a background recovery snapshot and spools live recordings to disk. After any unexpected crash or force-quit, reopening TinyDAW automatically offers Restore Project & Audio (full timeline + Clip List + rescued recordings) or Cancel.",
                                );
                                guide_bullet(
                                    ui,
                                    "Unsaved Exit Prompt (S / D / C):",
                                    "When quitting with unsaved project changes, press S (Save), D (Don't Save), or C / Esc (Cancel) directly from the keyboard.",
                                );
                                guide_tip(
                                    ui,
                                    "Because all media lives in the project's own media/ subfolder, you can zip or copy the entire project folder to another Mac or Windows PC and open it cleanly.",
                                );
                            }
                            _ => {
                                guide_h1(
                                    ui,
                                    if is_mac {
                                        "10. Keyboard Shortcuts (macOS)"
                                    } else if cfg!(target_os = "windows") {
                                        "10. Keyboard Shortcuts (Windows)"
                                    } else {
                                        "10. Keyboard Shortcuts (Linux)"
                                    },
                                );
                                for (sec_idx, (section_title, rows)) in
                                    SHORTCUT_SECTIONS.iter().enumerate()
                                {
                                    guide_h2(ui, section_title);
                                    egui::Grid::new(("obae_guide_sc", sec_idx))
                                        .striped(true)
                                        .min_col_width(165.0)
                                        .max_col_width((content_w - 200.0).max(180.0))
                                        .show(ui, |ui| {
                                            for (k, desc) in *rows {
                                                ui.label(
                                                    RichText::new(*k)
                                                        .font(FontId::monospace(10.5))
                                                        .color(Color32::from_rgb(245, 210, 75))
                                                        .strong(),
                                                );
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(*desc)
                                                            .size(11.5)
                                                            .color(Color32::from_rgb(225, 232, 244)),
                                                    )
                                                    .wrap(),
                                                );
                                                ui.end_row();
                                            }
                                        });
                                }
                            }
                        }
                    });
                    },
                );
            });
        });
}
