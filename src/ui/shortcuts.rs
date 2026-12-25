use egui::{Context, Key};

/// All QEP keyboard actions — adapted cleanly for macOS keyboards (Cmd/Option without OS conflicts)
/// while keeping full Windows Ctrl/Alt QEP parity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QepShortcut {
    // Transport & Arm+Play Recording
    PlayStopOrRollRecord, // Space: Stop if running; Roll Record if Armed (R/T); else Play
    EnterReturnToggle,    // Enter: alternates Playhead between Start marker and Track beginning (0)
    ArmRecordToggle,      // R: Arm / Disarm Record (then Space to roll)
    ArmRecordMarkerToggle,// T: Arm / Disarm Record from Next Marker (then Space to roll)
    Pause,
    StopOrDisarm,         // Esc (Space also stops playback/recording)
    LoopToggle,
    Rewind,
    Forward,
    ScrubDecrease,
    ScrubIncrease,
    GoToTime,

    // Advanced Broadcast Playback (1..6, F5/F6 or Cmd+[/], Cmd/Ctrl+J)
    PlaySelection,
    PlayOverSelection,
    PlayBeforeSelection,
    PlayAfterSelection,
    PlayStartOfSelection,
    PlayEndOfSelection,
    AuditionJump,
    AuditionIncrease,
    AuditionDecrease,

    // Clip List Playback & I/O
    PlayClipList,
    PlayStopClipList,
    OpenToClipList,
    SaveFromClipList,
    RenameClip,
    CopySelectionToClipList,
    CopyInvertedToClipList,

    // Three Cursors (Play, Start, End)
    PlayCursorPrevFrame,
    PlayCursorNextFrame,
    PlayCursorFastPrev,
    PlayCursorFastNext,
    PlayCursorToStart,
    PlayCursorToEnd,
    PlayCursorToBegin,
    PlayCursorToProjectEnd,
    PlayCursorPrevClip,
    PlayCursorNextClip,

    StartCursorPrevFrame,
    StartCursorNextFrame,
    StartCursorToPlay,
    StartCursorToBegin,
    StartCursorToEnd,

    EndCursorPrevFrame,
    EndCursorNextFrame,
    EndCursorToPlay,
    EndCursorToBegin,
    EndCursorToEnd,

    // Zoom & View
    ZoomInCoarse,
    ZoomOutCoarse,
    ZoomInFine,
    ZoomOutFine,
    ToggleWaveformZoom,   // X: toggle visual waveform zoom between 1x (-9 dB ref) and 2x
    ToggleFollowPlayhead, // ` (Backtick): Logic-style Catch / Follow Playhead toggle

    // Markers
    AddMarker,
    PrevMarker,
    NextMarker,

    // Tracks & Sync/Snap
    SelectTrack(usize),
    ArmFocusedTrackToggle, // Option+R: toggle Arm on focused track
    SyncAll,
    SyncTrack(usize),
    MuteTrack, // Option+M (macOS) / Alt+M (Windows): toggle Mute on focused track
    SoloTrack, // Option+S (macOS) / Alt+S (Windows): toggle Solo on focused track
    SnapToggle,

    // Editing & Levels
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    RippleDelete,
    SplitClipAtPlayhead,  // S: split clip(s) at Playhead position
    MuteSelectedClips,    // Cmd+M (macOS) / Ctrl+M (Windows): toggle Mute on selected/group/under-playhead clip(s)
    Erase,
    CropBoth,
    SelectCurrentClip,
    SelectAllTrack,
    FadeIn,
    FadeOut,
    NormalizeDialog,
    GainUp1Db,
    GainDown1Db,
    InsertSilencePreset(u8), // 0..5 -> 0.2, 0.5, 1, 5, 10s

    // File / Project / Help
    NewProject,
    OpenProject,
    SaveProject,
    ShowShortcuts,
}

/// Poll egui input for macOS-adapted + QEP-native keyboard shortcuts.
pub fn collect_shortcuts(ctx: &Context) -> Vec<QepShortcut> {
    if ctx.wants_keyboard_input() {
        return Vec::new();
    }

    let mut out = Vec::new();
    ctx.input(|i| {
        for ev in &i.events {
            // egui-winit intercepts OS clipboard keys (Cmd/Ctrl+C, X, V) and emits
            // Event::Copy / Event::Cut / Event::Paste instead of Event::Key!
            match ev {
                egui::Event::Cut => {
                    if !out.contains(&QepShortcut::Cut) {
                        out.push(QepShortcut::Cut);
                    }
                    continue;
                }
                egui::Event::Copy => {
                    let sc = if i.modifiers.alt && !i.modifiers.shift {
                        QepShortcut::CopyInvertedToClipList
                    } else if i.modifiers.shift && !i.modifiers.alt {
                        QepShortcut::CopySelectionToClipList
                    } else {
                        QepShortcut::Copy
                    };
                    if !out.contains(&sc) {
                        out.push(sc);
                    }
                    continue;
                }
                egui::Event::Paste(_) => {
                    if !out.contains(&QepShortcut::Paste) {
                        out.push(QepShortcut::Paste);
                    }
                    continue;
                }
                _ => {}
            }

            let egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } = ev
            else {
                continue;
            };

            let m = *modifiers;
            // On macOS, `m.command` is ⌘ (Cmd). On Windows, `m.command` is Ctrl.
            let primary = m.command;
            let primary_only = primary && !m.alt && !m.shift;
            let primary_shift = primary && m.shift && !m.alt;
            let primary_alt = primary && m.alt && !m.shift;
            let ctrl_only = m.ctrl && !m.command && !m.alt && !m.shift;
            let alt_only = m.alt && !m.ctrl && !m.command && !m.shift;
            let alt_shift = m.alt && m.shift && !m.ctrl && !m.command;
            let shift_only = m.shift && !m.ctrl && !m.command && !m.alt;
            let no_mod = !m.ctrl && !m.command && !m.alt && !m.shift;

            let sc = match key {
                // --- Help ---
                Key::F1 if no_mod => Some(QepShortcut::ShowShortcuts),

                // --- File / Undo / Clipboard (⌘ on Mac, Ctrl on Win) ---
                Key::Z if primary_shift => Some(QepShortcut::Redo),
                Key::Z if primary_only => Some(QepShortcut::Undo),
                Key::X if primary_only => Some(QepShortcut::Cut),
                Key::C if primary_alt => Some(QepShortcut::CopyInvertedToClipList),
                Key::C if primary_shift => Some(QepShortcut::CopySelectionToClipList),
                Key::C if primary_only => Some(QepShortcut::Copy),
                Key::V if primary_only => Some(QepShortcut::Paste),
                Key::E if primary_shift => Some(QepShortcut::SaveFromClipList),
                Key::E if primary_only => Some(QepShortcut::Erase),
                Key::T if primary_only => Some(QepShortcut::CropBoth),
                Key::A if primary_only => Some(QepShortcut::SelectAllTrack),
                Key::A if shift_only => Some(QepShortcut::SelectCurrentClip),
                Key::G if primary_only => Some(QepShortcut::GoToTime),
                Key::J if primary_only => Some(QepShortcut::AuditionJump),
                Key::M if primary_only => Some(QepShortcut::MuteSelectedClips),
                Key::K if primary_only => Some(QepShortcut::SnapToggle),
                Key::I if primary_only => Some(QepShortcut::OpenToClipList),
                Key::P if primary_only => Some(QepShortcut::PlayClipList),
                Key::N if primary_only => Some(QepShortcut::NewProject),
                Key::O if primary_only => Some(QepShortcut::OpenProject),
                Key::S if primary_only => Some(QepShortcut::SaveProject),

                // --- Ripple Delete (⌫ or ⌘⌫ or Del) ---
                Key::Delete | Key::Backspace if primary_only || ctrl_only || no_mod => {
                    Some(QepShortcut::RippleDelete)
                }

                // --- Clip List Play/Stop (⌥Space or ⌃Space — avoids macOS ⌘Space Spotlight!) ---
                Key::Space if alt_only || ctrl_only => Some(QepShortcut::PlayStopClipList),
                Key::Space if no_mod => Some(QepShortcut::PlayStopOrRollRecord),

                // --- Start / End Cursors to Playhead ---
                // Mac: ⌥↩ (Option+Enter, left key) sets START; ⌘↩ (Cmd+Enter, right key) sets END!
                // Win: Ctrl+Enter (left key) sets START; Alt+Enter (right key) sets END!
                Key::Enter if alt_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::StartCursorToPlay)
                    } else {
                        Some(QepShortcut::EndCursorToPlay)
                    }
                }
                Key::Enter if primary_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::EndCursorToPlay)
                    } else {
                        Some(QepShortcut::StartCursorToPlay)
                    }
                }
                Key::Enter if ctrl_only => Some(QepShortcut::StartCursorToPlay),
                Key::OpenBracket if no_mod => Some(QepShortcut::StartCursorToPlay),
                Key::CloseBracket if no_mod => Some(QepShortcut::EndCursorToPlay),
                // Plain Enter: alternates Playhead between Start marker and 00:00:00.00!
                Key::Enter if no_mod => Some(QepShortcut::EnterReturnToggle),

                // --- Audition Length Mac fallbacks without Fn keys (⌘[ / ⌘]) ---
                Key::OpenBracket if primary_only => Some(QepShortcut::AuditionDecrease),
                Key::CloseBracket if primary_only => Some(QepShortcut::AuditionIncrease),

                // --- Cursor Navigation (Mac: ⌥←/→ = Start, ⌘←/→ = End; Win: Ctrl+←/→ = Start, Alt+←/→ = End) ---
                Key::ArrowLeft if primary_shift => Some(QepShortcut::PlayCursorToStart),
                Key::ArrowRight if primary_shift => Some(QepShortcut::PlayCursorToEnd),
                Key::ArrowLeft if alt_shift => Some(QepShortcut::PlayCursorPrevClip),
                Key::ArrowRight if alt_shift => Some(QepShortcut::PlayCursorNextClip),

                Key::ArrowLeft if alt_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::StartCursorPrevFrame)
                    } else {
                        Some(QepShortcut::EndCursorPrevFrame)
                    }
                }
                Key::ArrowRight if alt_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::StartCursorNextFrame)
                    } else {
                        Some(QepShortcut::EndCursorNextFrame)
                    }
                }
                Key::ArrowLeft if primary_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::EndCursorPrevFrame)
                    } else {
                        Some(QepShortcut::StartCursorPrevFrame)
                    }
                }
                Key::ArrowRight if primary_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::EndCursorNextFrame)
                    } else {
                        Some(QepShortcut::StartCursorNextFrame)
                    }
                }
                Key::ArrowLeft if shift_only => Some(QepShortcut::PlayCursorFastPrev),
                Key::ArrowRight if shift_only => Some(QepShortcut::PlayCursorFastNext),
                Key::ArrowLeft if no_mod => Some(QepShortcut::PlayCursorPrevFrame),
                Key::ArrowRight if no_mod => Some(QepShortcut::PlayCursorNextFrame),

                Key::Home if alt_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::StartCursorToBegin)
                    } else {
                        Some(QepShortcut::EndCursorToBegin)
                    }
                }
                Key::End if alt_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::StartCursorToEnd)
                    } else {
                        Some(QepShortcut::EndCursorToEnd)
                    }
                }
                Key::Home if primary_only || ctrl_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::EndCursorToBegin)
                    } else {
                        Some(QepShortcut::StartCursorToBegin)
                    }
                }
                Key::End if primary_only || ctrl_only => {
                    if cfg!(target_os = "macos") {
                        Some(QepShortcut::EndCursorToEnd)
                    } else {
                        Some(QepShortcut::StartCursorToEnd)
                    }
                }
                Key::Home if shift_only => Some(QepShortcut::PlayCursorToStart),
                Key::End if shift_only => Some(QepShortcut::PlayCursorToEnd),
                Key::Home if no_mod => Some(QepShortcut::PlayCursorToBegin),
                Key::End if no_mod => Some(QepShortcut::PlayCursorToProjectEnd),

                Key::PageUp if shift_only => Some(QepShortcut::PlayCursorPrevClip),
                Key::PageDown if shift_only => Some(QepShortcut::PlayCursorNextClip),

                // --- Gain +/- 1 dB (⌘↑/↓ or +/-) & Zoom (↑/↓ coarse, ⇧↑/↓ fine) ---
                Key::ArrowUp if primary_only => Some(QepShortcut::GainUp1Db),
                Key::ArrowDown if primary_only => Some(QepShortcut::GainDown1Db),
                Key::Plus | Key::Equals if no_mod => Some(QepShortcut::GainUp1Db),
                Key::Minus if no_mod => Some(QepShortcut::GainDown1Db),

                Key::ArrowUp if shift_only => Some(QepShortcut::ZoomInFine),
                Key::ArrowDown if shift_only => Some(QepShortcut::ZoomOutFine),
                Key::ArrowUp if no_mod => Some(QepShortcut::ZoomInCoarse),
                Key::ArrowDown if no_mod => Some(QepShortcut::ZoomOutCoarse),

                // --- Insert Silence Presets (⌘1..5 on Mac, Ctrl+1..5 on Win) ---
                Key::Num1 if primary_only => Some(QepShortcut::InsertSilencePreset(0)),
                Key::Num2 if primary_only => Some(QepShortcut::InsertSilencePreset(1)),
                Key::Num3 if primary_only => Some(QepShortcut::InsertSilencePreset(2)),
                Key::Num4 if primary_only => Some(QepShortcut::InsertSilencePreset(3)),
                Key::Num5 if primary_only => Some(QepShortcut::InsertSilencePreset(4)),

                // --- Track Focus (⌥1..6) & Sync (⇧0..6) ---
                Key::Num1 if alt_only => Some(QepShortcut::SelectTrack(0)),
                Key::Num2 if alt_only => Some(QepShortcut::SelectTrack(1)),
                Key::Num3 if alt_only => Some(QepShortcut::SelectTrack(2)),
                Key::Num4 if alt_only => Some(QepShortcut::SelectTrack(3)),
                Key::Num5 if alt_only => Some(QepShortcut::SelectTrack(4)),
                Key::Num6 if alt_only => Some(QepShortcut::SelectTrack(5)),

                Key::Num0 if shift_only => Some(QepShortcut::SyncAll),
                Key::Num1 if shift_only => Some(QepShortcut::SyncTrack(0)),
                Key::Num2 if shift_only => Some(QepShortcut::SyncTrack(1)),
                Key::Num3 if shift_only => Some(QepShortcut::SyncTrack(2)),
                Key::Num4 if shift_only => Some(QepShortcut::SyncTrack(3)),
                Key::Num5 if shift_only => Some(QepShortcut::SyncTrack(4)),
                Key::Num6 if shift_only => Some(QepShortcut::SyncTrack(5)),

                // --- QEP Advanced Broadcast Playback (1..6) ---
                Key::Num1 if no_mod => Some(QepShortcut::PlaySelection),
                Key::Num2 if no_mod => Some(QepShortcut::PlayOverSelection),
                Key::Num3 if no_mod => Some(QepShortcut::PlayBeforeSelection),
                Key::Num4 if no_mod => Some(QepShortcut::PlayAfterSelection),
                Key::Num5 if no_mod => Some(QepShortcut::PlayStartOfSelection),
                Key::Num6 if no_mod => Some(QepShortcut::PlayEndOfSelection),

                // --- Single-key QEP Transport, Arm Record (R / T), Track Arm (⌥R), Markers, Scrub, Fades, Follow ---
                Key::Backtick if no_mod => Some(QepShortcut::ToggleFollowPlayhead),
                _ if no_mod && *physical_key == Some(Key::Backtick) => {
                    Some(QepShortcut::ToggleFollowPlayhead)
                }
                Key::R if alt_only => Some(QepShortcut::ArmFocusedTrackToggle),
                Key::R if no_mod => Some(QepShortcut::ArmRecordToggle),
                Key::T if no_mod => Some(QepShortcut::ArmRecordMarkerToggle),
                Key::P if no_mod => Some(QepShortcut::Pause),
                Key::Escape if no_mod => Some(QepShortcut::StopOrDisarm),
                Key::S if alt_only => Some(QepShortcut::SoloTrack),
                Key::S if no_mod => Some(QepShortcut::SplitClipAtPlayhead),
                Key::L if no_mod => Some(QepShortcut::LoopToggle),
                Key::X if no_mod => Some(QepShortcut::ToggleWaveformZoom),
                Key::B if no_mod => Some(QepShortcut::ScrubDecrease),
                Key::N if no_mod => Some(QepShortcut::ScrubIncrease),
                Key::M if alt_only => Some(QepShortcut::MuteTrack),
                Key::M if no_mod => Some(QepShortcut::AddMarker),
                Key::J if no_mod => Some(QepShortcut::PrevMarker),
                Key::K if no_mod => Some(QepShortcut::NextMarker),
                Key::I if no_mod => Some(QepShortcut::FadeIn),
                Key::O if no_mod => Some(QepShortcut::FadeOut),
                Key::Q if no_mod => Some(QepShortcut::NormalizeDialog),

                // --- Function keys (supported on full keyboards & Fn+F-keys) ---
                Key::F2 if no_mod => Some(QepShortcut::RenameClip),
                Key::F5 if no_mod => Some(QepShortcut::AuditionIncrease),
                Key::F6 if no_mod => Some(QepShortcut::AuditionDecrease),
                Key::F8 if no_mod => Some(QepShortcut::SnapToggle),
                Key::F9 if shift_only => Some(QepShortcut::CopyInvertedToClipList),
                Key::F9 if no_mod => Some(QepShortcut::CopySelectionToClipList),
                Key::F11 if no_mod => Some(QepShortcut::OpenToClipList),
                Key::F12 if no_mod => Some(QepShortcut::SaveFromClipList),

                _ => None,
            };

            if let Some(action) = sc {
                if !out.contains(&action) {
                    out.push(action);
                }
            }
        }
    });

    out
}
