# TinyDAW
## Complete User Guide (v1.0)

---

## 1. Introduction & Interface Overview

**TinyDAW** is a fast, standalone, cross-platform multi-track broadcast audio workstation designed for radio journalism, studio production, and rapid voice/interview editing on **macOS** and **Windows**.

### Main Workspace Layout

1. **Menu Bar (Top):** Access `File` (projects, imports, mixdown, Clip List Backup), `Edit` (Undo/Redo, clipboard, selection edits, fades, normalize), `Track` (add/remove tracks, EQ, Comp, arm/mute/sync), `Control` (transport & markers), `Audio / Session` (hardware drivers, sample rate, micro-crossfade), `View` (Clip List, Automation, Follow Playhead, **UI Scale / Low Vision 100%–150%**), `Help`, and a quick **`Aa`** UI Scale selector in the top-right corner.
2. **Control Deck (Upper Panel):**
   - **Time Clocks Cluster:** Real absolute timeline timecodes with top-aligned superscript hundredths (`HH:MM:SS cc`):
     - **Yellow `START`:** Selection Start marker (`S`).
     - **Green `LENGTH`:** Duration between `S` and `E`.
     - **Red `END`:** Selection End marker (`E`).
     - **Large White `PLAYHEAD`:** Current Playhead position + live transport/arm status badge (`READY`, `PLAY`, `PAUSE`, `REC ARMED`, `M-REC ARMED`, `PRE-ROLL`, `RECORDING`).
   - **Transport & Edit Controls:** Play/Roll Rec, Pause, Stop, Rewind/FF 5×, `ARM REC (R)`, `ARM MARKER (T)`, `OVERWRITE` / `INSERT` record modes, Live Markers (`+Marker`, `◀M`, `M▶`), Quick Edits (`Ripple Del`, `Erase`, `Crop`, `-1dB`, `+1dB`, `Fade In`, `Fade Out`, `Norm`), `SNAP`, `SYNC ALL`, **`▶| FOLLOW (\`)`** (Follow Playhead), Zoom controls, and `+ Track` / `- Track`.
3. **Timeline & Track Headers (Center):**
   - **Dynamic 1 to 16 Tracks + Stereo Out** (starts with 2 tracks by default; add up to 16).
   - **Time Ruler & Marker Lane** at the top, with draggable `S` (Start), `E` (End), and Playhead handles.
   - **Track Headers (Left):** Multi-track selection checkbox (`✓`), track name (double-click to rename; right-click → **`Minimal View`** on 1 or multiple selected tracks to show only `R/M/S`, Input, and Volume), `EQ` / `CMP` / `SLM` / `LIM` row (right-click any to quick-bypass), `R` (Arm), `M` (Mute), `S` (Solo), `SYNC`, Mono/Stereo (`MO`/`ST`) selector, Input Channel / **`Loopback record (stereo)`** selector, track volume fader (`-∞` to `+12 dB`, double-click resets to `0.0 dB`), **Panning (`PAN` L/C/R, double-click resets to Center)**, and **`RVB` (Reverb) / `DLY` (Delay)** buttons.
   - **Fixed `STEREO OUT` Master Strip (Bottom-Left):** Master volume (double-click resets to `0.0 dB`), Master 4-Band `EQ`, Master 1:2.4 `CMP`, Broadcast Brickwall Peak Limiter (`LIM`), a **`▾`/`▸` Minimize / Maximize** toggle, and **`View → Show STEREO OUT Strip`** to hide/show the entire bottom strip.
   - **Project Minimap (Bottom):** Full-project waveform overview of all tracks, markers, selection highlight, and draggable viewport window.
4. **Unified PPM Broadcast Meter & Collapsible Clip List (Right Side):**
   - **7-Segment Peak Readout & Vertical PPM Meter (`-60` to `+6 dB`):** Automatically switches between `OUT` (pre-DAC mix bus, unclamped above `0 dB`) and `IN` (whenever one or more tracks are armed and idle/recording).
   - **Clip List:** Staging bin for imported files, selection renders (`F9`), mono conversions, quick preview playback, drag-and-drop onto any track, and single or bulk export (`F12`). Click **`▸`** at the top-right to collapse Clip List to the right edge, and click the **`◂ CLIPS`** edge tab to reopen it in one click.
5. **Status Bar (Bottom):** Live feedback messages, centered background progress bar during long renders/exports, active selection info, record mode, micro-crossfade length, and total project duration.

---

## 2. Audio Setup, Drivers & `Loopback record (stereo)`

### Selecting Audio Interfaces
Open **`Audio / Session → Audio Devices & Drivers...`**:
- **Output Device & Input Device:** Choose your studio interface (e.g., Digigram, RME, Focusrite, built-in Mac/PC audio). On macOS, TinyDAW reads real CoreAudio hardware channel labels (e.g., `ADAT 1-2`, `MON L/R`).
- **On-Demand Hardware Input (Zero Console Feedback):** TinyDAW only opens the hardware Capture stream while **at least one hardware-routed track is armed (`R`)**. The moment all hardware tracks are disarmed, the Capture stream closes immediately — preventing hardware pass-through feedback on broadcast consoles (such as Lawo + Digigram setups) during playback and editing.
- **Software Input Monitoring:** Off by default for zero-latency console/hardware monitoring; enable only if monitoring through headphones directly from TinyDAW.
- **Session Sample Rate:** Choose `44100 Hz`, `48000 Hz` (broadcast default), or `96000 Hz`. Imported files are automatically resampled to match the session rate.

### `Loopback record (stereo)` (Excludes TinyDAW's Own Playback)
Every track includes a built-in **`Loopback record (stereo)`** option at the top of its Input dropdown:
- Captures **all system/PC output audio** (media players, browsers, VoIP/Zoom, etc.) digitally without external virtual cables and **without capturing TinyDAW's own playback**:
  - **Windows (10 Build 20348+ / Windows 11):** Uses native WASAPI Process Loopback (`EXCLUDE_TARGET_PROCESS_TREE`) with automatic fallback to standard WASAPI Loopback on older Windows 10 builds.
  - **macOS (14.2+ Sonoma / Sequoia):** Uses native CoreAudio Process Taps excluding TinyDAW's own process ID (macOS will ask once for *System Audio Recording* permission).
- Selecting `Loopback record (stereo)` automatically switches the track to **Stereo (`ST`)**.
- While only a `Loopback record (stereo)` track is armed, the hardware audio interface Capture stream stays completely closed — eliminating any chance of mixer feedback.

---

## 3. Transport, Cursors & Broadcast Auditioning

TinyDAW uses the classic **three-cursor broadcast workflow**:
- **Playhead (White):** Current playback/recording position.
- **Start Cursor (`S`, Yellow)** and **End Cursor (`E`, Red):** Define the active selection range for editing, auditioning, looping, and Clip List rendering.

### Playback & Transport
- **Play / Stop:** Press `Space` (or click `▶ Play`).
- **Return Playhead Toggle:** Press `Enter` to alternate the Playhead between the Selection Start (`S`) and `00:00:00 00`.
- **Pause:** Press `P`.
- **Stop / Disarm:** Press `Space` (or `Esc`).
- **Loop Playback:** Press `L` (or toggle `Loop` below the Clip List). Loop boundaries dynamically follow live edits to `S` and `E` while playing (and also apply during `B`/`N` Scrub playback).
- **Follow Playhead (`▶| FOLLOW`, `` ` ``):** Press `` ` `` (Backtick) or click **`▶| FOLLOW (\`)`** in the toolbar (or `View → Follow Playhead`) to toggle Logic-style Follow Playhead:
  - When **ON**, once the Playhead reaches the right side of the timeline (~80%), the view rolls smoothly in lockstep with the Playhead.
  - Manually scrolling horizontally (trackpad swipe, `Shift+Scroll`, or clicking/dragging the **Minimap**) **automatically pauses Follow Playhead** so the viewport never fights you while inspecting earlier waveforms or editing volume automation on another track.
  - Press `` ` `` (or click **`▶| FOLLOW (\`)`**) at any time to snap right back to the live Playhead and resume smooth rolling!
- **Scrubbing:** Press `B` (backward `-0.5×`) or `N` (forward `+0.5×`) repeatedly to adjust scrub speed; use toolbar `◀◀` / `▶▶` for `5×` Rewind / Fast Forward.
- **Fast Playhead Movement:**
  - `←` / `→`: Nudge Playhead by **1 frame (24 ms)**, or **1 ms** when deeply zoomed in.
  - `Shift + ←` / `Shift + →`: Fast Playhead nudge by **0.50 s** (or **0.10 s** when deeply zoomed in).

### Broadcast Audition Keys (`1`–`6`)
Audition length `T` defaults to `2.0 s` and can be adjusted in `0.5 s` steps (`F5`/`F6` or `Cmd+]`/`Cmd+[` on macOS, `Ctrl+]`/`Ctrl+[` on Windows):
- **`1` — Play Selection:** Plays from `S` to `E`.
- **`2` — Play Over Selection:** Plays `S - T` → `S`, jumps seamlessly with a micro-crossfade over the selection, and plays `E` → `E + T` (previewing a ripple cut before deleting!).
- **`3` — Play Before Selection:** Plays `S - T` → `S`.
- **`4` — Play After Selection:** Plays `E` → `E + T`.
- **`5` — Play Start of Selection:** Plays `S` → `S + T`.
- **`6` — Play End of Selection:** Plays `E - T` → `E`.
- **Audition Jump (`Cmd+J` macOS / `Ctrl+J` Windows):** Starts continuous playback `T` seconds before `S`.

---

## 4. Recording (Multi-Track, Overwrite/Insert & Punch-In from Marker)

1. Choose **Mono (`MO`)** or **Stereo (`ST`)** and select either a hardware input channel or **`Loopback record (stereo)`** on one or more tracks (up to 16 tracks simultaneously).
2. Click **`R`** on the track header (or press `Option+R` on macOS / `Alt+R` on Windows) to arm the track. The right-side PPM meter switches to `IN` and displays live input level.
3. Choose the **Record Mode** in the top Control Deck:
   - **`OVERWRITE`:** Replaces existing audio under the recording.
   - **`INSERT`:** Pushes existing audio to the right to make room for the new recording.
4. **Start Recording (Two-Step Broadcast Safety):**
   - Press **`R`** (or click `● ARM REC (R)`) to arm transport recording at the Playhead, then press **`Space`** to roll!
   - **Record from Next Marker (Pre-Roll Punch-In):** Drop a marker with `M` where you want recording to punch in, place the Playhead earlier, press **`T`** (`● ARM MARKER (T)`), then press **`Space`**. TinyDAW plays back pre-roll audio and automatically punches into record at the marker!
5. **Inspect Past Audio / Edit Automation While Recording:** You can freely scroll back in time or drag the Minimap while recording — **Follow Playhead** automatically pauses (and clicking tracks/automation never disturbs the live recording playhead). Press **`` ` ``** or click **`▶| FOLLOW (\`)`** to jump back to the live red recording waveform.
6. Press **`Space`** (or click **`■ Stop`**) to stop and commit all recorded tracks in a single Undo step. *(Broadcast Safety Lock: while recording is active, all other playback/audition controls — `1`–`6`, `B`/`N`, `P`, `S`, `Esc`, `◀◀`/`▶▶`, and Clip List preview — are ignored so an accidental keypress can never abort a live take.)*

---

## 5. Timeline Navigation, Selection & Fast Editing

### Selecting Audio & Multi-Track Selection
- **Drag in a waveform lane** to set `S` and `E`. Drag vertically across adjacent tracks to multi-select tracks simultaneously.
- **Track Checkboxes (`✓`):** Click `✓` on any track header (or `Cmd+Click` / `Ctrl+Click`, `Shift+Click`) to include/exclude tracks in multi-track operations (such as summing multiple tracks to the Clip List with `F9` or deleting multiple tracks with `- Track`).
- **Ruler Handles:** Drag the yellow **`S`** or red **`E`** handle directly on the Time Ruler (`S`/`E` handles take strict priority over the Playhead so you never lose your selection).
- **Double-Click a Track Header:** Selects all audio on that track.

### Clips, Slicing, Moving, Duplicating & Clip Groups
- **Clip Trim / Shrink-Resize (Bottom Corners):** Every clip displays cyan corner trim handles at its **bottom-left** and **bottom-right** corners. Drag them horizontally to non-destructively trim/shrink or re-expand the clip's start and end edges.
- **Mute Clip (`Cmd+M` macOS / `Ctrl+M` Windows):** Toggle non-destructive mute on the selected clip (or entire Clip Group / clip under Playhead), also available via right-click on any clip.
- **Ghost Clip Drop Preview:** Dragging any clip from the Clip List onto a track displays a transparent full-length ghost clip preview (with waveform silhouette and exact duration) showing where it will land.
- **Split Clip at Playhead (`S`):** Press **`S`** (or right-click → `Split Clip at Playhead (S)`) to cleanly split the clip under the Playhead on all selected tracks (and synchronized Clip Group members) in a single Undo step.
- **Instant Slice-on-Click / Slice-and-Drag:** If you have an active selection (`S`–`E`) inside a clip, clicking or dragging the clip's top header bar inside the selection instantly splits the clip into `Left | Selected | Right` in a single Undo step — and you can keep dragging smoothly across any number of tracks while holding the mouse button!
- **Move Clips:** Drag a clip's header (or hold **`Shift` + Drag** on the waveform) to move it along the track or vertically across tracks when `SYNC` is OFF.
- **Duplicate & Drag (`Option+Drag` macOS / `Alt+Drag` Windows):** Hold **`Option`** (macOS) or **`Alt`** (Windows) and drag any clip (or Clip Group) to duplicate it immediately and drop the copy anywhere on any track in a single Undo step.
- **Clip Groups (`Option+Click` macOS / `Alt+Click` Windows):**
  - Hold **`Option`** (macOS) or **`Alt`** (Windows) and click multiple clips across one or more tracks to multi-select them.
  - Right-click any selected clip → **`Group N Selected Clips`** (or click **`Grp(N)`** in the top-left corner) to bind them into a synchronized Clip Group with a colored **`[G#]`** badge (saved in `.tdaw / .obae` projects).
  - Moving, deleting (`Delete`/`Backspace` or right-click), or `Option/Alt+Drag` duplicating any member automatically applies to the entire Clip Group in 1 Undo step.
  - Right-click any grouped clip to **`Remove from Clip Group`** (removes only that clip), **`Ungroup All`**, or **`Delete Clip Group`**.
- **Auto-Match Overlap X-Fade:** Overlapping two clips on the same track automatically crossfades across the exact overlap duration (toggle **`Audio / Session → X-Fade: Auto-Match Overlap Length`** or set a fixed `0–2000 ms` duration).
- **Delete All Markers:** Right-click any marker tag (or the marker lane) and choose **`Delete All Markers`** (undoable in 1 step).
- **Shift Whole Track:** Hold **`Cmd+Shift+Drag`** (macOS) or **`Ctrl+Shift+Drag`** (Windows) to slide all clips and automation on a track together.
- **Track Vertical Resize:** Drag the divider line between tracks, or hold **`Option+Scroll`** (macOS) / **`Alt+Scroll`** (Windows) to zoom track heights. Double-click a divider (or click `Fit`) to reset heights evenly.
- **Horizontal Zoom:** `↑` / `↓` (coarse), `Shift+↑` / `Shift+↓` (fine), `Cmd/Ctrl + Scroll`, or toolbar `Z+`, `Z-`, `Z Sel`, `Z All`.
- **Waveform Visual Zoom:** Default `1×` (symmetric QEP-style waveform with dashed center axis & yellow `-9 dB` reference line); press **`X`** to toggle between `1×` and `2×`.

### Core Editing Operations
- **Ripple Delete (`Backspace` / `Delete`):** Removes the selection and closes the gap with an automatic click-free micro-crossfade (configurable `0–2000 ms` in `Audio / Session`). Respects **`SYNC`** locks on synced tracks!
- **Erase (`Cmd+E` / `Ctrl+E`):** Replaces the selection with silence without shifting following audio.
- **Crop Both (`Cmd+T` / `Ctrl+T`):** Keeps only the selected range and trims everything before `S` and after `E`.
- **Insert Silence:** Use `Cmd+1`..`5` (macOS) / `Ctrl+1`..`5` (Windows) or right-click menu for instant `0.2s`, `0.5s`, `1s`, `5s`, or `10s` silence insertion at the Playhead.
- **Peak Normalize (`Q`):** Press `Q` or click `Norm` (or `Edit → Peak Normalize...`) to normalize the selection (or full focused track) to a target dBFS ceiling (`-1`, `-3`, `-6`, `-9 dB`, or custom).
- **Undo / Redo:** Up to **100 levels** of Undo/Redo (`Cmd+Z` / `Shift+Cmd+Z` on macOS, `Ctrl+Z` / `Shift+Ctrl+Z` on Windows).

---

## 6. Volume Automation & Fades

Each track carries a non-destructive Pro Tools-style volume automation curve (`-∞` to `+12 dB`):
- **Add Breakpoint:** Double-click on the automation line/lane (while playing, Playhead continues rolling smoothly without jumping back!).
- **Delete Breakpoint:** Double-click an existing dot, or `Option+Click` (macOS) / `Alt+Click` (Windows) directly on a dot.
- **Reset Breakpoint to `0.0 dB`:** `Control+Click` (macOS) / `Ctrl+Click` (Windows) directly on any automation dot.
- **Marquee Multi-Select Points:** Hold **`Cmd+Drag`** (macOS) or **`Ctrl+Drag`** (Windows) across multiple automation dots to box-select them, drag them together as a group, or press **`Backspace`** to delete all selected points. Dragging any dot (or selected group) stops cleanly at adjacent breakpoints and never crosses over neighbors.
- **Selection Gain (`+` / `-` or `Cmd/Ctrl + ↑ / ↓`):** Nudges the selected range up or down by `1 dB` using clean 4-point automation ramps.
- **Fade In (`I`) / Fade Out (`O`):** Applies smooth broadcast volume fade-in or fade-out ramps across the current selection.

### Logic-Style Per-Clip Corner Fades & Bendable Curves
- **Visible Top Corner Handles:** Every clip displays visible corner handles at its top-left (Fade In) and top-right (Fade Out) right below the clip header bar. Drag horizontally to shape non-destructive clip fades with real-time waveform taper; double-click a corner handle to clear the fade.
- **Bend Fade Curves (`Linear ↔ Concave ↔ Convex`):** Click and drag **up or down** directly on any fade line to bend it from a straight line into a convex (upward arc) or concave (downward arc) curve. Double-click the fade line to reset back to linear.

### Accessibility: Low-Vision UI Scaling (`100%`–`150%`)
- Open **`View → UI Scale / Low Vision`** (or click **`Aa 100%`** in the top-right menu bar) to scale all text, clocks, buttons, meters, and controls cleanly to **`115%`**, **`125%` (Recommended for Low Vision)**, **`140%`**, or **`150%`**. Your chosen scale is saved automatically.

---

## 7. Track Channel Strip & Stereo Out Master Bus

### Per-Track DSP (`EQ`, `CMP`, `SLM`, `RVB` & `DLY` on every Track Header)
- **4-Band Broadcast EQ (`EQ`):** Low Shelf (`100 Hz`), Lo-Mid Bell (`600 Hz`), Hi-Mid Bell (`3.5 kHz`), High Shelf (`15.0 kHz`, Air / `>12 kHz`), `±12 dB` per band with `Active` checkbox and right-click quick-bypass.
- **One-Knob Compressor (`CMP`):** Smooth radio voice leveling (`1:2.4` ratio, `10 ms` attack, `200 ms` release) with live Gain Reduction meter.
- **Soft Limiter / Field Rescue (`SLM`):** Engineered specifically for raw journalist field recordings with extreme dynamic swings and sudden mic/wind spikes. Click **`SLM`** to immediately engage broadcast dynamics taming (`Light`, `Field Voice`, `Heavy Rescue` presets + Ceiling control), right-click **`SLM`** to toggle bypass, or click **`Bake SLM into Track Audio`** inside the SLM window to flatten the waveform on the timeline before hitting **`Q`** to Peak Normalize!
- **Per-Track Brickwall Limiter (`LIM`, next to `SLM`):** Channel brickwall peak limiter with `Drive`, `Ceiling` (`-1 / -3 / -9 dB` presets), `Release`, and live GR meter. Right-click `LIM` to quick-toggle on/off.
- **Per-Track Panning (`PAN`, below Volume fader):** Smooth `L / C / R` stereo balance pan; double-click resets cleanly to Center (`0`).
- **Stereo Reverb (`RVB`, below Volume fader):** Broadcast stereo reverb with **`Short` / `Long`** type selector, **Wet/Dry** rotary knob, and **Reverb Time** (`0.2–6.0 s`). Right-click `RVB` to quick-bypass.
- **Stereo Delay (`DLY`, below Volume fader):** Smooth stereo echo with **Wet/Dry** rotary knob and **Delay Time** (`20–1500 ms`). Right-click `DLY` to quick-bypass.

### Fixed `STEREO OUT` Master Bus (Bottom-Left)
Applies identically to **real-time playback** AND **all offline Clip List / Mixdown exports**:
- **Master Volume Fader** (`-∞` to `+12 dB`).
- **Master 4-Band EQ (`EQ`):** `100 Hz` / `600 Hz` / `3.5 kHz` / `15.0 kHz`.
- **Master One-Knob Compressor (`CMP`, 1:2.4).**
- **Broadcast Brickwall Peak Limiter (`LIM`):** Adjustable `Drive`, `Ceiling` (with `-1 dB`, `-3 dB`, `-9 dB` broadcast presets), `Release`, and live Gain Reduction meter.

---

## 8. Clip List, Bulk Export & Automatic Clip List Backup

### Working with the Clip List
- **Import Files (`F11`):** Import WAV, MP3, FLAC, OGG, AAC/M4A, AIFF, or drag-and-drop files from Finder/Explorer directly onto the Clip List or timeline.
- **Render Selection to Clip List (`F9`):** Renders the active selection (including automation, EQ, Comp, and Master Bus) on a background thread with a live status-bar progress bar. When **multiple tracks are selected**, `F9` sums all selected tracks into a single Clip List item (`Sum T1+T2→Clip`).
- **Inverted Selection to Clip List (`Shift+F9`):** Renders everything *outside* the selection seamlessly spliced together.
- **Make Track / Clip Mono:** Right-click a track header or clip → `Make Mono From ▸` (`Left`, `Right`, or `Both Mix`) to create a mono item in the Clip List.
- **Preview & Insert:** Double-click a Clip List item (or press `Option+Space` on macOS / `Alt+Space` on Windows) to audition it; click `↳ Insert` or drag-and-drop it onto any track. Press `F2` to rename.

### Single & Bulk Export (`F12`)
- **Single Clip Export:** Select a clip and press `F12` (or click `Export (F12)`). Choose **WAV** (`16-bit`, `24-bit`, `32-bit float` at `44.1 / 48 / 96 kHz`), **MP3** (`128 / 192 / 256 / 320 kbps` CBR), plus **AIFF / M4A / CAF** on macOS, and channel mode (`Keep Original`, `Stereo`, `Mono`).
- **Bulk Export:** Select multiple clips in the Clip List (via `✓` checkboxes, `Cmd/Ctrl+Click`, or `All`) and click `Export (N)`. Choose one destination folder and TinyDAW exports every clip in the background using its exact Clip List name.

### Automatic Clip List Backup (`File → Clip List Backup`)
- Toggle **`File → Clip List Backup`** to turn on automatic safety backups (persisted across sessions).
- Immediately creates a **`BACKUP/<d-m-y>/`** folder (for example, `BACKUP/6-12-2026/`) right next to `TinyDAW.app` (macOS) or `TinyDAW.exe` (Windows).
- Every clip exported/rendered to the Clip List (`F9`, `Shift+F9`, `Make Mono → Clip List`) is automatically encoded in the background as a fast, compact **96 kbps MP3** with a unique random filename (e.g., `clip_a4f91c2b.mp3`) — zero UI slowdown.

---

## 9. Projects (`.tdaw`) & Media Organization

- **Save / Save As (`Cmd+S` / `Ctrl+S`):** When you save a project as e.g. `MorningShow.tdaw`, TinyDAW creates a dedicated parent folder **`MorningShow/`** containing:
  - **`MorningShow/MorningShow.tdaw`** — the project file (tracks, clips, Clip FX, automation, markers, EQ/Comp/Limiter/Reverb/Delay, Clip List, and input routing).
  - **`MorningShow/media/`** — lossless 24-bit WAV audio assets referenced by the project.
- Subsequent saves overwrite `MorningShow/MorningShow.tdaw` directly without creating duplicate nested folders.
- **Open Project (`Cmd+O` / `Ctrl+O`):** Pick any `.tdaw` project file directly (also backwards-compatible with `.obae` and legacy `project.json` project folders).

---

## 10. Keyboard Shortcuts Summary

> **Note:** In TinyDAW's in-app **`Help → TinyDAW Keyboard Shortcuts (F1)`** dialog, macOS builds display macOS shortcuts exclusively and Windows builds display Windows shortcuts exclusively.

| Action | macOS | Windows |
|---|---|---|
| Play / Stop / Roll Armed Rec | `Space` | `Space` |
| Alternate Playhead: Start ↔ `00:00` | `↩` (Enter) | `Enter` |
| Pause / Stop & Disarm | `P` / `Esc` (or `Space`) | `P` / `Esc` (or `Space`) |
| Arm Record / Arm from Marker (then `Space`) | `R` / `T` | `R` / `T` |
| Arm / Disarm Focused Track | `⌥R` | `Alt+R` |
| Play Selection / Over / Before / After | `1` / `2` / `3` / `4` | `1` / `2` / `3` / `4` |
| Play Start / End of Sel / Audition Jump | `5` / `6` / `⌘J` | `5` / `6` / `Ctrl+J` |
| Audition Length `+0.5s` / `-0.5s` | `F5` / `F6` (or `⌘]` / `⌘[`) | `F5` / `F6` (or `Ctrl+]` / `Ctrl+[`) |
| Nudge Playhead `24ms` / Fast Nudge `±0.5s` | `←`/`→` / `⇧←`/`⇧→` | `←`/`→` / `Shift+←`/`→` |
| Loop / Scrub `-0.5×` / `+0.5×` | `L` / `B` / `N` | `L` / `B` / `N` |
| Toggle Follow Playhead (Catch / Scroll in Play) | `` ` `` | `` ` `` |
| Set Start / End Cursor to Playhead | `⌥↩` (or `[`) / `⌘↩` (or `]`) | `Ctrl+Enter` (or `[`) / `Alt+Enter` (or `]`) |
| Nudge Start / End Cursor (1 frame) | `⌥←`/`→` / `⌘←`/`→` | `Ctrl+←`/`→` / `Alt+←`/`→` |
| Jump Playhead to Start / End Cursor | `⇧⌘←`/`→` (or `⇧Home`/`End`) | `Shift+Ctrl+←`/`→` (or `Shift+Home`/`End`) |
| Jump Playhead to Prev / Next Clip | `⇧⌥←`/`→` (or `⇧PgUp`/`PgDn`) | `Shift+Alt+←`/`→` (or `Shift+PgUp`/`PgDn`) |
| Drop Marker / Prev / Next Marker | `M` / `J` / `K` | `M` / `J` / `K` |
| Move Clip / Shift Whole Track | `⇧+Drag` / `⌘+⇧+Drag` | `Shift+Drag` / `Ctrl+Shift+Drag` |
| Duplicate Clip (or Group) & Drag | `⌥+Drag` | `Alt+Drag` |
| Multi-Select Clips for Clip Group | `⌥+Click` | `Alt+Click` |
| Mute / Unmute Clip (or Clip Group) | `Cmd+M` | `Ctrl+M` |
| Reset Automation Dot to `0.0 dB` | `⌃+Click` on dot | `Ctrl+Click` on dot |
| Delete Automation Dot | Double-Click / `⌥+Click` | Double-Click / `Alt+Click` |
| Reset Track Vol / Pan / Stereo Out | Double-Click `VOL`/`PAN`/`OUT` | Double-Click `VOL`/`PAN`/`OUT` |
| Split Clip(s) at Playhead | `S` | `S` |
| Ripple Delete / Erase / Crop Both | `⌫` / `⌘E` / `⌘T` | `Backspace`/`Del` / `Ctrl+E` / `Ctrl+T` |
| Insert Silence (`0.2 / 0.5 / 1 / 5 / 10s`) | `⌘1` .. `⌘5` | `Ctrl+1` .. `Ctrl+5` |
| Selection Gain `+1 dB` / `-1 dB` | `+`/`-` (or `⌘↑`/`⌘↓`) | `+`/`-` (or `Ctrl+↑`/`Ctrl+↓`) |
| Fade In / Fade Out on Selection | `I` / `O` | `I` / `O` |
| Clip Corner Fade In/Out & Curve Bend | Drag top corners / Drag fade line `↑`/`↓` | Drag top corners / Drag fade line `↑`/`↓` |
| Peak Normalize Dialog | `Q` | `Q` |
| Horizontal Zoom Coarse / Fine | `↑`/`↓` / `⇧↑`/`⇧↓` | `↑`/`↓` / `Shift+↑`/`↓` |
| Toggle Waveform Zoom `1×` ↔ `2×` | `X` | `X` |
| Focus Track `1–6` / Sync All or `1–6` | `⌥1`..`6` / `⇧0`..`6` | `Alt+1`..`6` / `Shift+0`..`6` |
| Snap On/Off / Mute / Solo Focused Track | `F8` (or `Cmd+K`) / `Opt+M` / `Opt+S` | `F8` (or `Ctrl+K`) / `Alt+M` / `Alt+S` |
| Copy Selection / Inverted → Clip List | `F9` (`⇧⌘C`) / `⇧F9` (`⌥⌘C`) | `F9` (`Shift+Ctrl+C`) / `Shift+F9` (`Alt+Ctrl+C`) |
| Open to Clip List / Export from Clip List | `F11` (`⌘I`) / `F12` (`⇧⌘E`) | `F11` (`Ctrl+I`) / `F12` (`Shift+Ctrl+E`) |
| Rename Clip / Clip List Preview Play-Stop | `F2` / `⌥Space` | `F2` / `Alt+Space` (or `Ctrl+Space`) |
| Undo / Redo | `⌘Z` / `⇧⌘Z` | `Ctrl+Z` / `Shift+Ctrl+Z` |
| New / Open / Save Project | `⌘N` / `⌘O` / `⌘S` | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` |
| Open Keyboard Shortcuts | `F1` | `F1` |


---

## Highlights in TinyDAW v1.0

- **Automatic Crash Recovery (`Restore Project & Audio` / `Cancel`):** TinyDAW periodically writes an atomic background recovery snapshot and incrementally spools active recordings to disk. After any unexpected crash or force-quit, reopening TinyDAW offers **`Restore Project & Audio`** (full timeline, Clip List & rescued recordings) or **`Cancel`**.
- **Clip-Based Processing (`FX` Button in Every Clip Header):** Click **`FX`** on any clip header (or right-click → **Clip FX...**) to apply independent **Pan**, **4-Band EQ**, **CMP (1:2.4)**, **DLY (Stereo Delay)**, and **RVB (Stereo Reverb)** to that individual clip (all effects start off; **right-click the `FX` badge** to toggle Clip FX ON/OFF without losing your settings). Active clips highlight their `FX` badge in amber-gold; Clip FX renders identically in real-time playback and offline exports and persists in `.tdaw` projects.
- **Clip Reverse & Instant Left/Right Mono Override:** Right-click any clip → **Clip Actions** for **`Export Reversed to Clip List`** (`<name>_REV`), **`LEFT MONO Override (L → L+R)`**, or **`RIGHT MONO Override (R → L+R)`** (in-place dual-mono conversion, single Undo step).
- **`Shift + Drag` Vertical Lock Across Tracks:** Hold **`Shift`** while dragging a clip (or Clip Group) to another track to lock its exact horizontal timeline timestamp (`delta_s = 0`).
- **Direct Track Audio Drop & `STEREO OUT` New-Track Drop:** Drop OS audio files onto any track (or right-click any timestamp → **`Import Audio File Here...`**) to insert at that exact timestamp AND add to the Clip List. Drop an OS audio file or Clip List item onto the bottom **`STEREO OUT`** strip to create a new track at that exact drop position.
- **Instant `Control/Ctrl + Click` Automation Dot Reset:** Pressing `Control+Click` (macOS) or `Ctrl+Click` (Windows) on any volume automation dot snaps it visually and audibly to `0.0 dB` immediately on mouse-down.
- **Keyboard Shortcuts in Exit Confirmation Dialog:** When quitting with unsaved changes, underlined mnemonics let you press **`S`** (**S**ave), **`D`** (**D**on't Save), or **`C`** / **`Esc`** (**C**ancel) directly.
- **Save / Load Software Settings (`File` Menu):** Save and restore all TinyDAW software preferences (audio devices, sample rate, audition length, X-Fade, view toggles, UI scale, export options) as a portable JSON file — without saving projects or audio files.
