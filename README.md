<p align="center">
  <img src="assets/obae_icon_512.png" alt="TinyDAW Logo" width="128" height="128" />
</p>

<h1 align="center">TinyDAW</h1>

<p align="center">
  <strong>Fast, standalone, cross-platform multi-track audio recording &amp; voice editing workstation built in Rust.</strong>
</p>

<p align="center">
  <a href="https://tinydaw.com"><strong>🌐 Website (tinydaw.com)</strong></a>
  &nbsp;•&nbsp;
  <a href="https://github.com/nikoladorcol/TinyDAW/releases/latest"><strong>⬇ Download Latest Release</strong></a>
  &nbsp;•&nbsp;
  <a href="TinyDAW_User_Guide.md"><strong>📖 User Guide</strong></a>
  &nbsp;•&nbsp;
  <a href="https://www.patreon.com/cw/AudioKlub/membership"><strong>❤️ Support on Patreon</strong></a>
  &nbsp;•&nbsp;
  <a href="LICENSE"><strong>⚖️ GPL-3.0</strong></a>
</p>

---

## Why TinyDAW?

**TinyDAW** is a fast, standalone, cross-platform multi-track audio workstation designed from the ground up for radio journalists, broadcast audio engineers, and rapid voice/interview production. Inspired by classic three-cursor broadcast workstations, TinyDAW launches instantaneously as a single self-contained native binary with zero external dependencies, zero bloat, and keyboard-first editing speed.

## Key Features

- **Dynamic 1–16 Track Broadcast Timeline + Collapsible `STEREO OUT` & Clip List** (2 tracks by default, expandable up to 16) with crisp peak-accurate waveforms, bottom full-project Minimap (with live recording indicator), single-row **`STEREO OUT` Minimize/Maximize** toggle and **`View → Show STEREO OUT Strip`** hide/show, **Minimal Track View** (single or multi-selected tracks showing only `R/M/S`, Input & Volume), collapsible right-edge **Clip List** drawer (preserved on `New Project`), vertical track resizing, axis-locked smooth scrolling, double-click `0.0 dB` volume & Center pan reset, and inline track renaming.
- **Classic Three-Cursor Workflow & Broadcast Audition Keys (`1`–`6`):**
  - Real absolute timecode clocks (`START`, `LENGTH`, `END`, `PLAYHEAD`) with superscript hundredths (`HH:MM:SS cc`).
  - Instant **Play Over Selection (`2`)** with seamless micro-crossfade preview before cutting, plus Play Selection (`1`), Before (`3`), After (`4`), Start (`5`), End (`6`), and Audition Jump.
  - Fast Playhead nudging (`←/→` = 24 ms frame, `Shift+←/→` = ±0.50 s), dynamic live Looping (`L`, including in Scrub `B`/`N`), and **Logic-style Follow Playhead (`▶| FOLLOW`, `` ` ``)** that smoothly rolls at the right edge and auto-pauses whenever you manually scroll back to inspect earlier audio.
- **Multi-Track Recording, Broadcast Safety Lock & `Loopback record (stereo)`:**
  - Simultaneous multi-track recording across up to 16 tracks (`OVERWRITE` / `INSERT`) + **Pre-Roll Punch-In from Next Marker (`T` → `Space`)**.
  - **Broadcast Recording Safety Lock:** While recording is active, accidental playback/audition keys (`1`–`6`, `B`/`N`, `P`, `S`, `Esc`, Clip List preview, and timeline clicks) are locked out so only `Space` (or `■ Stop`) can end a live take.
  - **On-Demand Hardware Capture:** Opens your audio interface Capture stream *only* while a hardware track is armed — preventing pass-through feedback on broadcast consoles (such as Lawo / Digigram setups).
  - **Built-in `Loopback record (stereo)` per track:** Captures all system/PC output audio **excluding TinyDAW's own playback** with zero virtual cables (WASAPI Process Loopback on Windows 10/11, CoreAudio Process Taps on macOS 14.2+), with 1:1 playhead sync even during silence.
- **Fast Non-Destructive Editing, Direct Track Import, Clip Groups, Overlap X-Fade & Pro Tools Automation:**
  - **Direct Audio Drop & `STEREO OUT` New-Track Drop:** Drop OS audio files onto any track (or right-click → `Import Audio File Here...`) to place directly at that exact timestamp AND add to the Clip List. Drop an OS audio file or Clip List item onto the bottom **`STEREO OUT`** strip to create a new track at that exact position.
  - **`Shift + Drag` Vertical Lock, Clip Groups & `Option`/`Alt+Drag` Duplicate:** Hold `Shift` while dragging a clip (or Clip Group) across tracks to keep its exact horizontal timestamp locked. Hold `Option` (macOS) / `Alt` (Windows) + Click clips across multiple tracks to group them (`[G#]` badge), or `Option`/`Alt + Drag` to duplicate anywhere.
  - **Clip Reverse & Instant Left/Right Mono Override:** Right-click any clip → `Export Reversed to Clip List`, `LEFT MONO Override (L → L+R)`, or `RIGHT MONO Override (R → L+R)` (in-place, single Undo step).
  - **Auto-Match Overlap X-Fade, Logic-Style Corner Fades & Non-Destructive Clip Trim:** Overlapping clips on a track automatically crossfade across the exact overlap length (or fixed `0–2000 ms`). Drag a clip's **top corners** for live curved Fade In/Out and **bottom corners** for non-destructive Clip Trim / Shrink-Resize. Toggle **Mute Clip** (`Option+M` / `Alt+M`), and preview full-length transparent ghost clips when dragging from the Clip List.
  - Multi-track **Ripple Delete**, **Split Clip at Playhead (`S`)**, Erase, Crop Both, Copy/Cut/Paste, Insert Silence presets, **Instant Slice-on-Click** with continuous cross-track dragging, and **Delete All Markers** via right-click on any marker.
  - 100-level Undo/Redo, multi-track `SYNC` locking, `SNAP`, Peak Normalize (`Q`), Fade In/Out (`I`/`O`), ±1 dB selection gain ramps, Play-safe double-click automation dots, `Alt/Option+Click` dot delete, instant `Ctrl+Click` dot `0.0 dB` reset, neighbor-clamped automation dots, and marquee multi-select for automation breakpoints.
- **Clip-Based Processing (`FX`), Per-Track Channel Strip & `STEREO OUT` Master Bus:**
  - **Per-Clip Processing (`FX` button in every clip header):** Apply independent **Pan**, **4-Band EQ**, **CMP (1:2.4)**, **DLY (Stereo Delay)**, and **RVB (Stereo Reverb)** to any individual clip (all effects start off; right-click the `FX` badge to toggle Clip FX ON/OFF). Active clips light up amber-gold and render identically in real-time playback and offline exports.
  - Per-track **4-Band Broadcast EQ (`EQ`, `100 Hz / 600 Hz / 3.5 kHz / 15.0 kHz`)**, **One-Knob 1:2.4 Compressor (`CMP`)**, **Broadcast Field-Recording Soft Limiter (`SLM`)** (with optional undoable *Bake to Track*), and **Brickwall Peak Limiter (`LIM`)** — all with right-click quick-bypass.
  - Per-track **Stereo Pan (`PAN` L/C/R, double-click resets to Center)**, **Stereo Reverb (`RVB`)** (*Short / Long* type, Wet/Dry knob, RT60 `0.2–6.0 s`), and **Stereo Delay (`DLY`)** (Wet/Dry knob, Delay Time `20–1500 ms`) below every track's volume fader.
  - Fixed **`STEREO OUT`** Master Bus with Master Volume, 4-Band EQ, 1:2.4 Comp, and **Broadcast Brickwall Peak Limiter** (`-1 / -3 / -9 dB` presets), applied identically to real-time playback and offline exports.
  - Unified `-60..+6 dB` broadcast PPM meter with 7-segment peak readout (auto-switching `IN`/`OUT`).
- **Clip List, Bulk Export & Automatic Daily Backup:**
  - Background-threaded **Selection → Clip List (`F9`)**, **Multi-Track Sum → Clip List**, **Inverted Selection (`Shift+F9`)**, **Reverse Clip**, and **Make Mono** renders.
  - Export **WAV** (`16/24-bit PCM`, `32-bit float`, `44.1/48/96 kHz`), **MP3** (`128–320 kbps` CBR), plus **AIFF/M4A/CAF** on macOS — single clip or **Bulk Export** of multi-selected clips.
  - Optional **`File → Clip List Backup`** automatically saves compact 96 kbps MP3 safety backups in `BACKUP/<d-m-y>/` right next to TinyDAW.
- **Crash Recovery, Portable Software Settings, Low-Vision UI Scale & Keyboard Exit Prompt:**
  - **Automatic Crash Recovery (`Restore Project` / `Restore Audio`):** Background zero-stutter autosave + incremental live-recording disk spooling automatically offer to restore your full project (including unfinished live takes) or rescue all audio clips into a fresh Clip List after any crash or force-quit.
  - **`File → Save Software Settings...` / `Load Software Settings...`** saves and restores all application preferences (audio devices, sample rate, audition/X-Fade, view toggles, UI scale, export options) as portable JSON without bundling projects or audio files.
  - One-click **`Aa`** UI Scale selector (`100%–150%`) for Low-Vision accessibility.
  - Confirmation modal on exit whenever a project has unsaved changes with underlined mnemonics & instant keyboard shortcuts: **`S`** (*Save*), **`D`** (*Don't Save*), **`C`** / `Esc` (*Cancel*).
- **Self-Contained `.tdaw` (and `.obae`) Projects & Built-in Documentation:**
  - Saving `Show.tdaw` creates a clean `Show/` folder containing `Show/Show.tdaw` and lossless 24-bit WAV assets in `Show/media/` (full backwards compatibility with `.obae` projects).
  - Platform-specific Keyboard Shortcuts (`F1`) and a full interactive English **User Guide** right inside the `Help` menu.

---

## Download

Pre-built binaries for **macOS (Apple Silicon)**, **Windows (64-bit portable `.exe`)**, and **Linux (`x86_64`)** are published on [**tinydaw.com**](https://tinydaw.com) and the [**GitHub Releases**](https://github.com/nikoladorcol/TinyDAW/releases) page.

- **Windows:** Download `TinyDAW-*-Windows-x64.exe` and double-click — 100% portable, no installer or DLLs required.
- **macOS:** Download and unzip `TinyDAW-*-macOS-AppleSilicon.zip`, drag `TinyDAW.app` to Applications. *(Ad-hoc signed — right-click → Open on first launch if macOS Gatekeeper asks.)*
- **Linux:** Download and extract `TinyDAW-*-Linux-x86_64.tar.gz` and run `./tinydaw`.

---

## Building from Source

Requires the [Rust toolchain](https://rustup.rs/) (stable).

### macOS
```bash
cargo build --release
./target/release/tinydaw
```

### Windows (x86_64 MSVC)
```powershell
cargo build --release
.\target\release\tinydaw.exe
```

### Linux (Debian / Ubuntu)
```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libasound2-dev libgtk-3-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libgl1-mesa-dev
cargo build --release
./target/release/tinydaw
```

### Running Unit Tests
```bash
cargo test
```

---

## Documentation

Read the full [**TinyDAW User Guide**](TinyDAW_User_Guide.md) (also accessible offline inside TinyDAW via **`Help → TinyDAW User Guide...`** and **`Help → TinyDAW Keyboard Shortcuts (F1)`**).

## Support the Community

TinyDAW is 100% free and open-source. If it helps your radio, podcast, or studio workflow, you can support [**Audio Klub**](https://www.audioklub.org/en.html) — the independent audio community where TinyDAW started — on [**Patreon**](https://www.patreon.com/cw/AudioKlub/membership).

## License

TinyDAW is free and open-source software licensed under the **GNU General Public License v3.0 (GPL-3.0)**. See [LICENSE](LICENSE) for full terms.
