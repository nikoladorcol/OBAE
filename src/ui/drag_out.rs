//! Native OS Outbound Drag-and-Drop from TinyDAW's Clip List into external apps
//! (Jutel QEP, Sound Forge, Logic Pro, Pro Tools, Reaper, Windows Explorer, macOS Finder, etc.):
//! - While dragging a Clip List item *inside* TinyDAW, internal ghost-clip drop onto Tracks / STEREO OUT runs normally.
//! - The instant the dragged pointer exits TinyDAW's window bounds while the left mouse button is held down,
//!   TinyDAW stages clean PCM `.wav` file(s) in `<temp>/TinyDAW_Drag/` and hands off a native OS file drag session:
//!   - **Windows:** Win32 OLE `DoDragDrop` using the official Shell `IShellItemArray::BindToHandler(BHID_DataObject)`
//!     (`CF_HDROP` + `Shell IDList Array` + `FileNameW`) + `IDropSource`.
//!   - **macOS:** AppKit `NSView::beginDraggingSessionWithItems:event:source:` with `NSURL` file pasteboard writers
//!     and native `NSWorkspace` WAV file icons.

use crate::media::{export_audio, ExportChannels, ExportFormat, ExportOptions, WavBitDepth};
use crate::model::AudioBuffer;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

static DRAG_SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn drag_root_dir() -> PathBuf {
    std::env::temp_dir().join("TinyDAW_Drag")
}

/// Remove stale temporary drag folders older than 2 hours (never deletes freshly dropped files
/// that target DAWs like Jutel QEP or Logic Pro may still be reading asynchronously).
pub fn cleanup_stale_drag_files() {
    let root = drag_root_dir();
    let Ok(rd) = std::fs::read_dir(&root) else {
        return;
    };
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(2 * 3600))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    for entry in rd.flatten() {
        let path = entry.path();
        let is_old = entry
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| t < cutoff)
            .unwrap_or(false);
        if is_old {
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

fn sanitize_clip_filename(raw: &str) -> String {
    let mut out: String = raw
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    if out.is_empty() {
        out = "TinyDAW_Clip".to_string();
    }
    // Strip trailing .wav if already present so we never create `name.wav.wav`
    if out.len() > 4 && out[out.len() - 4..].eq_ignore_ascii_case(".wav") {
        out.truncate(out.len() - 4);
    }
    if out.is_empty() {
        "TinyDAW_Clip".to_string()
    } else {
        out
    }
}

/// Export one or more Clip List buffers into a fresh temporary subfolder as standard PCM `.wav`
/// files ready for OS drag-and-drop into any DAW or file manager.
pub fn stage_clips_for_external_drag(
    clips: &[(String, Arc<AudioBuffer>)],
    wav_bit_depth: WavBitDepth,
) -> Result<Vec<PathBuf>, String> {
    if clips.is_empty() {
        return Err("No clips to drag".to_string());
    }
    cleanup_stale_drag_files();

    let seq = DRAG_SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    let session_dir = drag_root_dir().join(format!("drag_{}_{}", std::process::id(), seq));
    std::fs::create_dir_all(&session_dir)
        .map_err(|e| format!("Could not create temp drag folder: {}", e))?;

    // Use standard PCM WAV (16-bit or 24-bit; fall back from Float32 to Int24 for maximum
    // compatibility with legacy broadcast editors like Jutel QEP and Sound Forge 10).
    let safe_depth = match wav_bit_depth {
        WavBitDepth::Int16 => WavBitDepth::Int16,
        WavBitDepth::Int24 | WavBitDepth::Float32 => WavBitDepth::Int24,
    };

    let mut paths = Vec::with_capacity(clips.len());
    let mut used_names: Vec<String> = Vec::with_capacity(clips.len());

    for (name, buf) in clips {
        let base = sanitize_clip_filename(name);
        let mut candidate = base.clone();
        let mut suffix = 2usize;
        while used_names
            .iter()
            .any(|u| u.eq_ignore_ascii_case(&candidate))
        {
            candidate = format!("{}_{}", base, suffix);
            suffix += 1;
        }
        used_names.push(candidate.clone());

        let path = session_dir.join(format!("{}.wav", candidate));
        let opts = ExportOptions {
            format: ExportFormat::Wav,
            wav_bit_depth: safe_depth,
            mp3_bitrate_kbps: 192,
            sample_rate: buf.sample_rate,
            channels: ExportChannels::KeepOriginal,
        };
        export_audio(&path, buf, &opts)?;
        paths.push(path);
    }

    Ok(paths)
}

// =============================================================================
// WINDOWS IMPLEMENTATION — Win32 OLE DoDragDrop + Official Shell IDataObject
// =============================================================================

#[cfg(target_os = "windows")]
mod platform {
    use std::path::PathBuf;
    use windows::core::{implement, Result, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{
        BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, POINT, RECT, S_OK,
    };
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{
        DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, DROPEFFECT,
        DROPEFFECT_COPY,
    };
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetActiveWindow, GetAsyncKeyState, VK_LBUTTON,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_DataObject, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};

    /// Returns true if the primary mouse button is currently held down AND the OS cursor
    /// has crossed outside TinyDAW's client area (triggering seamless drag-out to external apps).
    pub fn is_primary_drag_outside_window() -> bool {
        unsafe {
            if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                return false;
            }
            let hwnd = GetActiveWindow();
            if hwnd.is_invalid() {
                return false;
            }
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_err() {
                return false;
            }
            let mut cr = RECT::default();
            if GetClientRect(hwnd, &mut cr).is_err() {
                return false;
            }
            let mut tl = POINT {
                x: cr.left,
                y: cr.top,
            };
            let mut br = POINT {
                x: cr.right,
                y: cr.bottom,
            };
            if !ClientToScreen(hwnd, &mut tl).as_bool() || !ClientToScreen(hwnd, &mut br).as_bool()
            {
                return false;
            }
            // Shrink by 2px so dragging straight to the edge of a maximized window or taskbar triggers reliably
            let margin = 2;
            pt.x <= tl.x + margin
                || pt.x >= br.x - margin
                || pt.y <= tl.y + margin
                || pt.y >= br.y - margin
        }
    }

    #[implement(IDropSource)]
    struct TinyDawDropSource;

    impl IDropSource_Impl for TinyDawDropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: BOOL,
            grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
                return DRAGDROP_S_DROP;
            }
            S_OK
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    pub fn start_external_file_drag(paths: &[PathBuf]) -> std::result::Result<(), String> {
        if paths.is_empty() {
            return Err("No files to drag".to_string());
        }
        unsafe {
            let ole_init = OleInitialize(None).is_ok();

            let mut pidls: Vec<*mut ITEMIDLIST> = Vec::with_capacity(paths.len());
            for p in paths {
                let mut wide: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().collect();
                wide.push(0);
                let pidl = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
                if !pidl.is_null() {
                    pidls.push(pidl);
                }
            }

            if pidls.is_empty() {
                if ole_init {
                    OleUninitialize();
                }
                return Err("Could not build Windows Shell item list for drag".to_string());
            }

            let const_pidls: Vec<*const ITEMIDLIST> =
                pidls.iter().map(|&p| p as *const ITEMIDLIST).collect();
            let res: Result<()> = (|| {
                let item_array = SHCreateShellItemArrayFromIDLists(&const_pidls)?;
                let data_obj: IDataObject = item_array.BindToHandler(None, &BHID_DataObject)?;
                let drop_source: IDropSource = TinyDawDropSource.into();
                let mut effect = DROPEFFECT(0);
                let _ = DoDragDrop(&data_obj, &drop_source, DROPEFFECT_COPY, &mut effect);
                Ok(())
            })();

            for pidl in pidls {
                ILFree(Some(pidl as *const ITEMIDLIST));
            }
            if ole_init {
                OleUninitialize();
            }

            res.map_err(|e| format!("Windows OLE drag-and-drop failed: {}", e))
        }
    }
}

// =============================================================================
// macOS IMPLEMENTATION — AppKit NSView beginDraggingSessionWithItems
// =============================================================================

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{c_char, c_void};
    use std::path::PathBuf;
    use std::sync::OnceLock;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }

    type Id = *mut c_void;
    type Cls = *mut c_void;
    type Sel = *mut c_void;

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Cls;
        fn objc_allocateClassPair(superclass: Cls, name: *const c_char, extra_bytes: usize) -> Cls;
        fn objc_registerClassPair(cls: Cls);
        fn class_addMethod(cls: Cls, name: Sel, imp: *const c_void, types: *const c_char) -> bool;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
    }

    unsafe extern "C" fn drag_source_op_mask(
        _this: Id,
        _cmd: Sel,
        _session: Id,
        _context: isize,
    ) -> usize {
        // NSDragOperationCopy = 1
        1
    }

    fn get_drag_source_class() -> Cls {
        static CLS_CELL: OnceLock<usize> = OnceLock::new();
        let addr = *CLS_CELL.get_or_init(|| unsafe {
            let name = b"TinyDawExternalDragSource\0".as_ptr() as *const c_char;
            let existing = objc_getClass(name);
            if !existing.is_null() {
                return existing as usize;
            }
            let super_cls = objc_getClass(b"NSObject\0".as_ptr() as *const c_char);
            let cls = objc_allocateClassPair(super_cls, name, 0);
            if cls.is_null() {
                return 0;
            }
            let sel = sel_registerName(
                b"draggingSession:sourceOperationMaskForDraggingContext:\0".as_ptr()
                    as *const c_char,
            );
            class_addMethod(
                cls,
                sel,
                drag_source_op_mask as *const c_void,
                b"Q@:@q\0".as_ptr() as *const c_char,
            );
            objc_registerClassPair(cls);
            cls as usize
        });
        addr as Cls
    }

    /// Returns true if the primary mouse button is currently held down AND the OS cursor
    /// has crossed outside TinyDAW's key window bounds.
    pub fn is_primary_drag_outside_window() -> bool {
        unsafe {
            let ns_event_cls = objc_getClass(b"NSEvent\0".as_ptr() as *const c_char);
            let ns_app_cls = objc_getClass(b"NSApplication\0".as_ptr() as *const c_char);
            if ns_event_cls.is_null() || ns_app_cls.is_null() {
                return false;
            }
            let msg_usize: unsafe extern "C" fn(Id, Sel) -> usize =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_point: unsafe extern "C" fn(Id, Sel) -> NSPoint =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_id: unsafe extern "C" fn(Id, Sel) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_rect: unsafe extern "C" fn(Id, Sel) -> NSRect =
                std::mem::transmute(objc_msgSend as *const c_void);

            let sel_buttons =
                sel_registerName(b"pressedMouseButtons\0".as_ptr() as *const c_char);
            if (msg_usize(ns_event_cls, sel_buttons) & 1) == 0 {
                return false;
            }

            let sel_shared = sel_registerName(b"sharedApplication\0".as_ptr() as *const c_char);
            let app = msg_id(ns_app_cls, sel_shared);
            if app.is_null() {
                return false;
            }
            let sel_key = sel_registerName(b"keyWindow\0".as_ptr() as *const c_char);
            let win = msg_id(app, sel_key);
            if win.is_null() {
                return false;
            }
            let sel_frame = sel_registerName(b"frame\0".as_ptr() as *const c_char);
            let frame = msg_rect(win, sel_frame);

            let sel_mouse = sel_registerName(b"mouseLocation\0".as_ptr() as *const c_char);
            let pt = msg_point(ns_event_cls, sel_mouse);

            let margin = 2.0;
            pt.x <= frame.origin.x + margin
                || pt.x >= frame.origin.x + frame.size.width - margin
                || pt.y <= frame.origin.y + margin
                || pt.y >= frame.origin.y + frame.size.height - margin
        }
    }

    pub fn start_external_file_drag(paths: &[PathBuf]) -> std::result::Result<(), String> {
        if paths.is_empty() {
            return Err("No files to drag".to_string());
        }
        unsafe {
            let ns_app_cls = objc_getClass(b"NSApplication\0".as_ptr() as *const c_char);
            let ns_str_cls = objc_getClass(b"NSString\0".as_ptr() as *const c_char);
            let ns_url_cls = objc_getClass(b"NSURL\0".as_ptr() as *const c_char);
            let ns_drag_item_cls = objc_getClass(b"NSDraggingItem\0".as_ptr() as *const c_char);
            let ns_mut_arr_cls = objc_getClass(b"NSMutableArray\0".as_ptr() as *const c_char);
            let ns_ws_cls = objc_getClass(b"NSWorkspace\0".as_ptr() as *const c_char);
            let src_cls = get_drag_source_class();
            if ns_app_cls.is_null()
                || ns_str_cls.is_null()
                || ns_url_cls.is_null()
                || ns_drag_item_cls.is_null()
                || ns_mut_arr_cls.is_null()
                || ns_ws_cls.is_null()
                || src_cls.is_null()
            {
                return Err("AppKit drag-and-drop classes unavailable".to_string());
            }

            let msg_id: unsafe extern "C" fn(Id, Sel) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_id_cstr: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_id_id: unsafe extern "C" fn(Id, Sel, Id) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_void_id: unsafe extern "C" fn(Id, Sel, Id) =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_void_rect_id: unsafe extern "C" fn(Id, Sel, NSRect, Id) =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_pt_pt_id: unsafe extern "C" fn(Id, Sel, NSPoint, Id) -> NSPoint =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_pt: unsafe extern "C" fn(Id, Sel) -> NSPoint =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_drag_sess: unsafe extern "C" fn(Id, Sel, Id, Id, Id) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);

            let sel_shared = sel_registerName(b"sharedApplication\0".as_ptr() as *const c_char);
            let app = msg_id(ns_app_cls, sel_shared);
            let sel_key = sel_registerName(b"keyWindow\0".as_ptr() as *const c_char);
            let win = msg_id(app, sel_key);
            if win.is_null() {
                return Err("No active macOS window for drag session".to_string());
            }
            let sel_view = sel_registerName(b"contentView\0".as_ptr() as *const c_char);
            let view = msg_id(win, sel_view);
            if view.is_null() {
                return Err("No active macOS contentView for drag session".to_string());
            }

            let ns_event_cls = objc_getClass(b"NSEvent\0".as_ptr() as *const c_char);
            let sel_cur_ev = sel_registerName(b"currentEvent\0".as_ptr() as *const c_char);
            let mut event = msg_id(app, sel_cur_ev);
            let msg_usize: unsafe extern "C" fn(Id, Sel) -> usize =
                std::mem::transmute(objc_msgSend as *const c_void);
            let msg_isize: unsafe extern "C" fn(Id, Sel) -> isize =
                std::mem::transmute(objc_msgSend as *const c_void);
            let sel_type = sel_registerName(b"type\0".as_ptr() as *const c_char);
            let is_mouse_drag_ev = !event.is_null() && matches!(msg_usize(event, sel_type), 1 | 6);

            let sel_mouse = sel_registerName(b"mouseLocation\0".as_ptr() as *const c_char);
            let screen_pt = msg_pt(ns_event_cls, sel_mouse);
            let msg_pt_pt: unsafe extern "C" fn(Id, Sel, NSPoint) -> NSPoint =
                std::mem::transmute(objc_msgSend as *const c_void);
            let sel_conv_scr =
                sel_registerName(b"convertPointFromScreen:\0".as_ptr() as *const c_char);
            let win_pt = msg_pt_pt(win, sel_conv_scr, screen_pt);

            if !is_mouse_drag_ev && !ns_event_cls.is_null() {
                let sel_win_num = sel_registerName(b"windowNumber\0".as_ptr() as *const c_char);
                let win_num = msg_isize(win, sel_win_num);
                let msg_make_ev: unsafe extern "C" fn(
                    Id,
                    Sel,
                    usize,
                    NSPoint,
                    usize,
                    f64,
                    isize,
                    Id,
                    isize,
                    isize,
                    f32,
                ) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
                let sel_make_ev = sel_registerName(
                    b"mouseEventWithType:location:modifierFlags:timestamp:windowNumber:context:eventNumber:clickCount:pressure:\0"
                        .as_ptr() as *const c_char,
                );
                // NSEventTypeLeftMouseDragged = 6
                event = msg_make_ev(
                    ns_event_cls,
                    sel_make_ev,
                    6,
                    win_pt,
                    0,
                    0.0,
                    win_num,
                    std::ptr::null_mut(),
                    0,
                    1,
                    1.0,
                );
            }
            if event.is_null() {
                return Err("No active macOS drag event available".to_string());
            }

            let sel_conv = sel_registerName(b"convertPoint:fromView:\0".as_ptr() as *const c_char);
            let view_pt = msg_pt_pt_id(view, sel_conv, win_pt, std::ptr::null_mut());

            let sel_ws = sel_registerName(b"sharedWorkspace\0".as_ptr() as *const c_char);
            let ws = msg_id(ns_ws_cls, sel_ws);
            let sel_icon = sel_registerName(b"iconForFile:\0".as_ptr() as *const c_char);

            let sel_array = sel_registerName(b"array\0".as_ptr() as *const c_char);
            let items = msg_id(ns_mut_arr_cls, sel_array);
            let sel_add = sel_registerName(b"addObject:\0".as_ptr() as *const c_char);
            let sel_str_utf8 = sel_registerName(b"stringWithUTF8String:\0".as_ptr() as *const c_char);
            let sel_url_path = sel_registerName(b"fileURLWithPath:\0".as_ptr() as *const c_char);
            let sel_alloc = sel_registerName(b"alloc\0".as_ptr() as *const c_char);
            let sel_init_pw =
                sel_registerName(b"initWithPasteboardWriter:\0".as_ptr() as *const c_char);
            let sel_set_frame =
                sel_registerName(b"setDraggingFrame:contents:\0".as_ptr() as *const c_char);
            let sel_autorelease = sel_registerName(b"autorelease\0".as_ptr() as *const c_char);

            for (idx, p) in paths.iter().enumerate() {
                let mut cbytes = p.to_string_lossy().as_bytes().to_vec();
                cbytes.push(0);
                let ns_path = msg_id_cstr(ns_str_cls, sel_str_utf8, cbytes.as_ptr() as *const c_char);
                if ns_path.is_null() {
                    continue;
                }
                let ns_url = msg_id_id(ns_url_cls, sel_url_path, ns_path);
                if ns_url.is_null() {
                    continue;
                }
                let item_raw = msg_id(ns_drag_item_cls, sel_alloc);
                let item = msg_id_id(item_raw, sel_init_pw, ns_url);
                if item.is_null() {
                    continue;
                }
                let icon = msg_id_id(ws, sel_icon, ns_path);
                let offset = (idx as f64) * 6.0;
                let frame = NSRect {
                    origin: NSPoint {
                        x: view_pt.x - 24.0 + offset,
                        y: view_pt.y - 24.0 - offset,
                    },
                    size: NSSize {
                        width: 48.0,
                        height: 48.0,
                    },
                };
                msg_void_rect_id(item, sel_set_frame, frame, icon);
                let item = msg_id(item, sel_autorelease);
                msg_void_id(items, sel_add, item);
            }

            let sel_new = sel_registerName(b"new\0".as_ptr() as *const c_char);
            let source = msg_id(msg_id(src_cls, sel_new), sel_autorelease);
            let sel_begin = sel_registerName(
                b"beginDraggingSessionWithItems:event:source:\0".as_ptr() as *const c_char,
            );
            let session = msg_drag_sess(view, sel_begin, items, event, source);
            if session.is_null() {
                return Err("macOS could not start drag session".to_string());
            }
            Ok(())
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod platform {
    use std::path::PathBuf;

    pub fn is_primary_drag_outside_window() -> bool {
        false
    }

    pub fn start_external_file_drag(_paths: &[PathBuf]) -> Result<(), String> {
        Err("External OS file drag-out is currently supported on Windows and macOS".to_string())
    }
}

pub use platform::{is_primary_drag_outside_window, start_external_file_drag};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stage_clips_for_external_drag_writes_clean_wav_files() {
        let buf = Arc::new(AudioBuffer::new(
            1,
            "Tramp: prevod/1".to_string(),
            48_000,
            vec![0.0, 0.25, -0.25, 0.0],
            Some(vec![0.0, 0.1, -0.1, 0.0]),
        ));
        let paths = stage_clips_for_external_drag(
            &[
                ("Tramp: prevod/1.wav".to_string(), buf.clone()),
                ("Tramp: prevod/1".to_string(), buf),
            ],
            WavBitDepth::Int24,
        )
        .expect("stage wavs");
        assert_eq!(paths.len(), 2);
        assert!(paths[0].is_file());
        assert!(paths[1].is_file());
        assert_eq!(
            paths[0].file_name().and_then(|n| n.to_str()),
            Some("Tramp_ prevod_1.wav")
        );
        assert_eq!(
            paths[1].file_name().and_then(|n| n.to_str()),
            Some("Tramp_ prevod_1_2.wav")
        );
        if let Some(dir) = paths[0].parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
