//! Built-in stereo PC/System Output Loopback capture that **excludes OBAE's own playback**:
//! - **Windows (10 Build 20348+ / 11):** WASAPI Process Loopback via
//!   `ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK)` with
//!   `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE` (current PID).
//!   Automatically falls back to standard default-render WASAPI Loopback on older Windows 10 builds.
//! - **macOS (14.2+ Sonoma / Sequoia):** CoreAudio Process Tap (`CATapDescription` +
//!   `AudioHardwareCreateProcessTap`) using `initStereoGlobalTapButExcludeProcesses`
//!   excluding OBAE's own process object ID, routed through a private CoreAudio Aggregate Device.
//! - Stream is opened **strictly on-demand** only while at least one loopback track is armed,
//!   and immediately closed/destroyed when all loopback tracks are disarmed.

use crate::audio::SharedAudioState;
use crate::model::MAX_TRACKS;
use parking_lot::Mutex;
use rtrb::Producer;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub type RecTxArray = Arc<[Mutex<Producer<(f32, f32)>>; MAX_TRACKS]>;

/// Push captured stereo `(L, R)` loopback samples into the unified input meter and all
/// armed loopback tracks (never routed to software input monitoring to avoid feedback).
pub(crate) fn push_loopback_stereo_frames(
    shared: &SharedAudioState,
    rec_txs: &RecTxArray,
    frames_lr: &[(f32, f32)],
) {
    if frames_lr.is_empty() {
        return;
    }

    let mut armed_lb = [false; MAX_TRACKS];
    let mut any_lb = false;
    for t in 0..MAX_TRACKS {
        if shared.track_armed[t].load(Ordering::Relaxed)
            && shared.track_input_loopback[t].load(Ordering::Relaxed)
        {
            armed_lb[t] = true;
            any_lb = true;
        }
    }
    if !any_lb {
        return;
    }

    let mut pk_l = 0.0_f32;
    let mut pk_r = 0.0_f32;
    for &(l, r) in frames_lr {
        pk_l = pk_l.max(l.abs());
        pk_r = pk_r.max(r.abs());
    }
    SharedAudioState::store_peak_max(&shared.input_peak_l, pk_l);
    SharedAudioState::store_peak_max(&shared.input_peak_r, pk_r);

    if shared.recording_active.load(Ordering::Relaxed) {
        for t in 0..MAX_TRACKS {
            if !armed_lb[t] {
                continue;
            }
            if let Some(mut tx) = rec_txs[t].try_lock() {
                for &(l, r) in frames_lr {
                    let _ = tx.push((l, r));
                }
            }
        }
    }
}

// =============================================================================
// WINDOWS IMPLEMENTATION — WASAPI Process Loopback (Excludes OBAE's own playback)
// =============================================================================

#[cfg(target_os = "windows")]
mod platform {
    use super::{push_loopback_stereo_frames, RecTxArray};
    use crate::audio::SharedAudioState;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::thread::JoinHandle;
    use windows::core::{implement, Interface, IUnknown, HRESULT, PROPVARIANT};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Media::Audio::{
        ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
        IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
        AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
        eConsole, eRender,
    };
    use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
    use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IAgileObject,
        IAgileObject_Impl, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
    use windows::Win32::System::Variant::VT_BLOB;

    const WAVE_FORMAT_PCM_TAG: u16 = 1;
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: windows::core::GUID =
        windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const KSDATAFORMAT_SUBTYPE_PCM: windows::core::GUID =
        windows::core::GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

    /// Exact Win32 `PROPVARIANT` layout for `VT_BLOB` without taking ownership (so `Drop`
    /// never calls `PropVariantClear` on our stack-allocated `AUDIOCLIENT_ACTIVATION_PARAMS`).
    #[repr(C)]
    struct PropVariantBlob {
        vt: u16,
        w_reserved1: u16,
        w_reserved2: u16,
        w_reserved3: u16,
        cb_size: u32,
        p_blob_data: *mut u8,
    }

    const _: () = assert!(size_of::<PropVariantBlob>() == size_of::<PROPVARIANT>());

    #[derive(Clone, Copy)]
    enum SampleEncoding {
        F32,
        I16,
        I24,
        I32,
    }

    #[derive(Clone, Copy)]
    struct CaptureFormat {
        sample_rate: u32,
        channels: usize,
        encoding: SampleEncoding,
    }

    #[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
    struct LoopbackActivationHandler {
        event: HANDLE,
    }

    impl IAgileObject_Impl for LoopbackActivationHandler_Impl {}

    impl IActivateAudioInterfaceCompletionHandler_Impl for LoopbackActivationHandler_Impl {
        fn ActivateCompleted(
            &self,
            _activateoperation: Option<&IActivateAudioInterfaceAsyncOperation>,
        ) -> windows::core::Result<()> {
            unsafe {
                let _ = SetEvent(self.event);
            }
            Ok(())
        }
    }

    pub struct LoopbackStream {
        stop_flag: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
        pub sample_rate: u32,
    }

    impl LoopbackStream {
        pub fn start(
            preferred_sr: u32,
            shared: Arc<SharedAudioState>,
            rec_txs: RecTxArray,
        ) -> Result<Self, String> {
            let stop_flag = Arc::new(AtomicBool::new(false));
            let stop_c = stop_flag.clone();
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);

            let thread = std::thread::Builder::new()
                .name("tinydaw-wasapi-loopback".to_string())
                .spawn(move || {
                    run_wasapi_loopback_thread(preferred_sr, shared, rec_txs, stop_c, ready_tx);
                })
                .map_err(|e| format!("Failed to spawn loopback thread: {}", e))?;

            match ready_rx.recv() {
                Ok(Ok(sr)) => Ok(Self {
                    stop_flag,
                    thread: Some(thread),
                    sample_rate: sr,
                }),
                Ok(Err(e)) => {
                    stop_flag.store(true, Ordering::Relaxed);
                    let _ = thread.join();
                    Err(e)
                }
                Err(_) => {
                    stop_flag.store(true, Ordering::Relaxed);
                    let _ = thread.join();
                    Err("PC Loopback thread exited unexpectedly".to_string())
                }
            }
        }
    }

    impl Drop for LoopbackStream {
        fn drop(&mut self) {
            self.stop_flag.store(true, Ordering::Relaxed);
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
        }
    }

    fn parse_waveformat(wfx_ptr: *const WAVEFORMATEX) -> Result<CaptureFormat, String> {
        unsafe {
            let wfx = &*wfx_ptr;
            let sr = wfx.nSamplesPerSec.max(8000);
            let ch = (wfx.nChannels as usize).max(1);
            let bits = wfx.wBitsPerSample;
            let tag = wfx.wFormatTag;

            let encoding = if tag == WAVE_FORMAT_IEEE_FLOAT as u16 && bits == 32 {
                SampleEncoding::F32
            } else if tag == WAVE_FORMAT_PCM_TAG {
                match bits {
                    16 => SampleEncoding::I16,
                    24 => SampleEncoding::I24,
                    32 => SampleEncoding::I32,
                    _ => return Err(format!("Unsupported WASAPI PCM bit depth: {}", bits)),
                }
            } else if tag == WAVE_FORMAT_EXTENSIBLE as u16 {
                let ext = &*(wfx_ptr as *const WAVEFORMATEXTENSIBLE);
                let sub = ext.SubFormat;
                if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                    SampleEncoding::F32
                } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
                    match bits {
                        16 => SampleEncoding::I16,
                        24 => SampleEncoding::I24,
                        32 => SampleEncoding::I32,
                        _ => {
                            return Err(format!(
                                "Unsupported WASAPI EXT PCM bit depth: {}",
                                bits
                            ))
                        }
                    }
                } else {
                    return Err("Unsupported WASAPI EXT SubFormat".to_string());
                }
            } else {
                return Err(format!("Unsupported WASAPI format tag: {}", tag));
            };

            Ok(CaptureFormat {
                sample_rate: sr,
                channels: ch,
                encoding,
            })
        }
    }

    /// Primary path (Windows 10 Build 20348+ / Windows 11):
    /// Captures ALL system render audio EXCEPT OBAE's own process tree!
    unsafe fn activate_process_loopback_excluding_obae(
        target_sr: u32,
    ) -> Result<(IAudioClient, CaptureFormat), String> {
        let done_event = CreateEventW(None, false, false, None)
            .map_err(|e| format!("CreateEventW failed: {}", e))?;

        let handler: IActivateAudioInterfaceCompletionHandler =
            LoopbackActivationHandler { event: done_event }.into();

        let mut act_params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: std::process::id(),
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };

        let pv_blob = PropVariantBlob {
            vt: VT_BLOB.0,
            w_reserved1: 0,
            w_reserved2: 0,
            w_reserved3: 0,
            cb_size: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            p_blob_data: &mut act_params as *mut AUDIOCLIENT_ACTIVATION_PARAMS as *mut u8,
        };

        let op = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&pv_blob as *const PropVariantBlob as *const PROPVARIANT),
            &handler,
        );

        let op = match op {
            Ok(o) => o,
            Err(e) => {
                let _ = CloseHandle(done_event);
                return Err(format!("ActivateAudioInterfaceAsync failed: {}", e));
            }
        };

        let wait_res = WaitForSingleObject(done_event, 5000);
        let _ = CloseHandle(done_event);
        if wait_res != WAIT_OBJECT_0 {
            return Err("Timed out waiting for Process Loopback activation".to_string());
        }

        let mut hr = HRESULT(0);
        let mut iface: Option<IUnknown> = None;
        op.GetActivateResult(&mut hr, &mut iface)
            .map_err(|e| format!("GetActivateResult failed: {}", e))?;
        hr.ok()
            .map_err(|e| format!("Process Loopback activation HRESULT: {}", e))?;

        let client: IAudioClient = iface
            .ok_or_else(|| "Process Loopback returned null IAudioClient".to_string())?
            .cast()
            .map_err(|e| format!("Cast to IAudioClient failed: {}", e))?;

        // Per Microsoft WASAPI docs, Process Loopback does not implement GetMixFormat();
        // initialize directly with our desired Stereo 32-bit IEEE Float format (trying target_sr then 48000/44100).
        let mut candidates = vec![target_sr.max(44100)];
        if !candidates.contains(&48000) {
            candidates.push(48000);
        }
        if !candidates.contains(&44100) {
            candidates.push(44100);
        }

        let mut last_err = String::new();
        for sr in candidates {
            let wfx = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                nChannels: 2,
                nSamplesPerSec: sr,
                nAvgBytesPerSec: sr * 8,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            // First try with AUTOCONVERTPCM, then without (some builds reject AUTOCONVERTPCM on Process Loopback)
            for flags in [
                AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            ] {
                match client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    200_000, // 20 ms buffer
                    0,
                    &wfx,
                    None,
                ) {
                    Ok(()) => {
                        return Ok((
                            client,
                            CaptureFormat {
                                sample_rate: sr,
                                channels: 2,
                                encoding: SampleEncoding::F32,
                            },
                        ));
                    }
                    Err(e) => {
                        last_err = format!("{}", e);
                    }
                }
            }
        }

        Err(format!("Process Loopback Initialize failed: {}", last_err))
    }

    /// Fallback path for older Windows 10 builds (< 20348): standard WASAPI Loopback on default output.
    unsafe fn activate_default_render_loopback() -> Result<(IAudioClient, CaptureFormat), String> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("MMDeviceEnumerator failed: {}", e))?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| format!("GetDefaultAudioEndpoint failed: {}", e))?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("AudioClient Activate failed: {}", e))?;

        let mix_ptr = client
            .GetMixFormat()
            .map_err(|e| format!("GetMixFormat failed: {}", e))?;
        let fmt = parse_waveformat(mix_ptr);
        let init_res = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            200_000,
            0,
            mix_ptr,
            None,
        );
        CoTaskMemFree(Some(mix_ptr as *const _));

        init_res.map_err(|e| format!("Default Loopback Initialize failed: {}", e))?;
        Ok((client, fmt?))
    }

    fn run_wasapi_loopback_thread(
        preferred_sr: u32,
        shared: Arc<SharedAudioState>,
        rec_txs: RecTxArray,
        stop_flag: Arc<AtomicBool>,
        ready_tx: mpsc::SyncSender<Result<u32, String>>,
    ) {
        unsafe {
            let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_ok = com_hr.is_ok();

            let activation = activate_process_loopback_excluding_obae(preferred_sr)
                .or_else(|_| activate_default_render_loopback());

            let (client, fmt) = match activation {
                Ok(v) => v,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    if com_ok {
                        CoUninitialize();
                    }
                    return;
                }
            };

            let sample_event = match CreateEventW(None, false, false, None) {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("CreateEventW failed: {}", e)));
                    if com_ok {
                        CoUninitialize();
                    }
                    return;
                }
            };

            if let Err(e) = client.SetEventHandle(sample_event) {
                let _ = CloseHandle(sample_event);
                let _ = ready_tx.send(Err(format!("SetEventHandle failed: {}", e)));
                if com_ok {
                    CoUninitialize();
                }
                return;
            }

            let capture: IAudioCaptureClient = match client.GetService() {
                Ok(c) => c,
                Err(e) => {
                    let _ = CloseHandle(sample_event);
                    let _ = ready_tx.send(Err(format!("GetService(IAudioCaptureClient): {}", e)));
                    if com_ok {
                        CoUninitialize();
                    }
                    return;
                }
            };

            if let Err(e) = client.Start() {
                let _ = CloseHandle(sample_event);
                let _ = ready_tx.send(Err(format!("Loopback Start failed: {}", e)));
                if com_ok {
                    CoUninitialize();
                }
                return;
            }

            let _ = ready_tx.send(Ok(fmt.sample_rate));

            let mut stereo_buf: Vec<(f32, f32)> = Vec::with_capacity(4096);
            let mut silence_buf: Vec<(f32, f32)> = Vec::with_capacity(4096);
            let mut rec_active_prev = false;
            let mut rec_pushed: u64 = 0;
            let gap_tol = (fmt.sample_rate as u64 * 60 / 1000).max(256); // 60 ms jitter tolerance

            while !stop_flag.load(Ordering::Relaxed) {
                let _ = WaitForSingleObject(sample_event, 15);
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }

                let rec_now = shared.recording_active.load(Ordering::Relaxed);
                if !rec_now {
                    rec_active_prev = false;
                    rec_pushed = 0;
                } else if !rec_active_prev {
                    rec_active_prev = true;
                    rec_pushed = 0;
                }

                let mut got_packet = false;
                loop {
                    let next_frames = match capture.GetNextPacketSize() {
                        Ok(n) => n,
                        Err(_) => break,
                    };
                    if next_frames == 0 {
                        break;
                    }
                    got_packet = true;

                    let mut data_ptr: *mut u8 = std::ptr::null_mut();
                    let mut num_frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if capture
                        .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                        .is_err()
                    {
                        break;
                    }

                    stereo_buf.clear();
                    let nf = num_frames as usize;
                    let is_silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0
                        || data_ptr.is_null();

                    if is_silent {
                        stereo_buf.resize(nf, (0.0, 0.0));
                    } else {
                        let ch = fmt.channels.max(1);
                        match fmt.encoding {
                            SampleEncoding::F32 => {
                                let slice = std::slice::from_raw_parts(
                                    data_ptr as *const f32,
                                    nf * ch,
                                );
                                for f in 0..nf {
                                    let l = slice[f * ch];
                                    let r = if ch >= 2 { slice[f * ch + 1] } else { l };
                                    stereo_buf.push((l, r));
                                }
                            }
                            SampleEncoding::I16 => {
                                let slice = std::slice::from_raw_parts(
                                    data_ptr as *const i16,
                                    nf * ch,
                                );
                                for f in 0..nf {
                                    let l = slice[f * ch] as f32 / 32768.0;
                                    let r = if ch >= 2 {
                                        slice[f * ch + 1] as f32 / 32768.0
                                    } else {
                                        l
                                    };
                                    stereo_buf.push((l, r));
                                }
                            }
                            SampleEncoding::I24 => {
                                let slice = std::slice::from_raw_parts(data_ptr, nf * ch * 3);
                                let read24 = |off: usize| -> f32 {
                                    let b0 = slice[off] as i32;
                                    let b1 = (slice[off + 1] as i32) << 8;
                                    let b2 = (slice[off + 2] as i8 as i32) << 16;
                                    (b0 | b1 | b2) as f32 / 8388608.0
                                };
                                for f in 0..nf {
                                    let base = f * ch * 3;
                                    let l = read24(base);
                                    let r = if ch >= 2 { read24(base + 3) } else { l };
                                    stereo_buf.push((l, r));
                                }
                            }
                            SampleEncoding::I32 => {
                                let slice = std::slice::from_raw_parts(
                                    data_ptr as *const i32,
                                    nf * ch,
                                );
                                for f in 0..nf {
                                    let l = slice[f * ch] as f32 / 2147483648.0;
                                    let r = if ch >= 2 {
                                        slice[f * ch + 1] as f32 / 2147483648.0
                                    } else {
                                        l
                                    };
                                    stereo_buf.push((l, r));
                                }
                            }
                        }
                    }

                    let _ = capture.ReleaseBuffer(num_frames);

                    // If WASAPI was silent/stalled before this packet arrived while recording,
                    // pad the exact elapsed silence directly against the master Playhead clock!
                    if rec_active_prev {
                        let expected = shared.expected_rec_frames(fmt.sample_rate);
                        let target_before = expected.saturating_sub(nf as u64);
                        if target_before > rec_pushed + gap_tol {
                            let pad = (target_before - rec_pushed)
                                .min(fmt.sample_rate as u64 * 2) as usize;
                            silence_buf.clear();
                            silence_buf.resize(pad, (0.0, 0.0));
                            push_loopback_stereo_frames(&shared, &rec_txs, &silence_buf);
                            rec_pushed += pad as u64;
                        }
                    }

                    push_loopback_stereo_frames(&shared, &rec_txs, &stereo_buf);
                    if rec_active_prev {
                        rec_pushed += nf as u64;
                    }
                }

                // While recording with NO system audio playing, Windows WASAPI stops firing
                // sample_event — synthesize exact silence locked 1:1 to the master Playhead!
                if !got_packet && rec_active_prev {
                    let expected = shared.expected_rec_frames(fmt.sample_rate);
                    if expected > rec_pushed {
                        let need = (expected - rec_pushed)
                            .min((fmt.sample_rate as u64 / 5).max(512)) as usize;
                        silence_buf.clear();
                        silence_buf.resize(need, (0.0, 0.0));
                        push_loopback_stereo_frames(&shared, &rec_txs, &silence_buf);
                        rec_pushed += need as u64;
                    }
                }
            }

            let _ = client.Stop();
            let _ = CloseHandle(sample_event);
            if com_ok {
                CoUninitialize();
            }
        }
    }
}

// =============================================================================
// macOS IMPLEMENTATION — CoreAudio Process Tap (macOS 14.2+, Excludes OBAE!)
// =============================================================================

#[cfg(target_os = "macos")]
mod platform {
    use super::{push_loopback_stereo_frames, RecTxArray};
    use crate::audio::SharedAudioState;
    use std::ffi::{c_char, c_void};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    type AudioObjectID = u32;
    type AudioDeviceIOProcID = *mut c_void;
    type OSStatus = i32;
    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type ObjcId = *mut c_void;
    type ObjcClass = *mut c_void;
    type ObjcSel = *mut c_void;

    const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = u32::from_be_bytes(*b"glob");
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT: u32 = u32::from_be_bytes(*b"inpt");
    const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
    const K_AUDIO_HARDWARE_PROPERTY_TRANSLATE_PID_TO_PROCESS_OBJECT: u32 =
        u32::from_be_bytes(*b"id2p");
    const K_AUDIO_DEVICE_PROPERTY_STREAM_FORMAT: u32 = u32::from_be_bytes(*b"sfmt");
    const K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED: u32 = 1 << 5;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    static AGG_COUNTER: AtomicU64 = AtomicU64::new(1);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioStreamBasicDescription {
        sample_rate: f64,
        format_id: u32,
        format_flags: u32,
        bytes_per_packet: u32,
        frames_per_packet: u32,
        bytes_per_frame: u32,
        channels_per_frame: u32,
        bits_per_channel: u32,
        reserved: u32,
    }

    #[repr(C)]
    struct AudioBuffer {
        number_channels: u32,
        data_byte_size: u32,
        data: *mut c_void,
    }

    #[repr(C)]
    struct AudioBufferList {
        number_buffers: u32,
        buffers: [AudioBuffer; 1],
    }

    type AudioDeviceIOProc = unsafe extern "C" fn(
        in_device: AudioObjectID,
        in_now: *const c_void,
        in_input_data: *const AudioBufferList,
        in_input_time: *const c_void,
        out_output_data: *mut AudioBufferList,
        in_output_time: *const c_void,
        in_client_data: *mut c_void,
    ) -> OSStatus;

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyData(
            object_id: AudioObjectID,
            address: *const AudioObjectPropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> OSStatus;

        fn AudioHardwareCreateAggregateDevice(
            in_description: CFDictionaryRef,
            out_device_id: *mut AudioObjectID,
        ) -> OSStatus;

        fn AudioHardwareDestroyAggregateDevice(in_device_id: AudioObjectID) -> OSStatus;

        fn AudioDeviceCreateIOProcID(
            in_device: AudioObjectID,
            in_proc: AudioDeviceIOProc,
            in_client_data: *mut c_void,
            out_io_proc_id: *mut AudioDeviceIOProcID,
        ) -> OSStatus;

        fn AudioDeviceDestroyIOProcID(
            in_device: AudioObjectID,
            in_io_proc_id: AudioDeviceIOProcID,
        ) -> OSStatus;

        fn AudioDeviceStart(
            in_device: AudioObjectID,
            in_proc_id: AudioDeviceIOProcID,
        ) -> OSStatus;

        fn AudioDeviceStop(
            in_device: AudioObjectID,
            in_proc_id: AudioDeviceIOProcID,
        ) -> OSStatus;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        static kCFTypeArrayCallBacks: c_void;

        fn CFStringCreateWithCString(
            alloc: CFAllocatorRef,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;

        fn CFNumberCreate(
            alloc: CFAllocatorRef,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> CFTypeRef;

        fn CFDictionaryCreate(
            alloc: CFAllocatorRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;

        fn CFArrayCreate(
            alloc: CFAllocatorRef,
            values: *const CFTypeRef,
            num_values: isize,
            callbacks: *const c_void,
        ) -> CFArrayRef;

        fn CFRelease(cf: CFTypeRef);
    }

    const K_CF_NUMBER_SINT32_TYPE: isize = 3;

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> ObjcClass;
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
    }

    extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    const RTLD_DEFAULT: *mut c_void = (-2isize) as *mut c_void;

    type FnCreateProcessTap = unsafe extern "C" fn(ObjcId, *mut AudioObjectID) -> OSStatus;
    type FnDestroyProcessTap = unsafe extern "C" fn(AudioObjectID) -> OSStatus;

    struct TapSync {
        base: Instant,
        /// Nanoseconds since `base` when `tap_io_proc` last ran (0 = not yet).
        last_io_ns: AtomicU64,
        /// Frames pushed during current recording take (by io_proc or silence pumper).
        rec_pushed: AtomicU64,
        /// Serializes silence-pumper vs tap_io_proc pushes so they never race or double-push.
        push_lock: parking_lot::Mutex<()>,
        stop: AtomicBool,
    }

    impl TapSync {
        fn now_ns(&self) -> u64 {
            (self.base.elapsed().as_nanos() as u64).max(1)
        }
    }

    struct TapCallbackCtx {
        shared: Arc<SharedAudioState>,
        rec_txs: RecTxArray,
        sync: Arc<TapSync>,
        sample_rate: u32,
        non_interleaved: bool,
    }

    unsafe extern "C" fn tap_io_proc(
        _in_device: AudioObjectID,
        _in_now: *const c_void,
        in_input_data: *const AudioBufferList,
        _in_input_time: *const c_void,
        _out_output_data: *mut AudioBufferList,
        _in_output_time: *const c_void,
        in_client_data: *mut c_void,
    ) -> OSStatus {
        if in_input_data.is_null() || in_client_data.is_null() {
            return 0;
        }
        let ctx = &*(in_client_data as *const TapCallbackCtx);
        let now_ns = ctx.sync.now_ns();
        ctx.sync.last_io_ns.store(now_ns, Ordering::Relaxed);

        let abl = &*in_input_data;
        let num_bufs = abl.number_buffers as usize;
        if num_bufs == 0 {
            return 0;
        }
        let bufs = std::slice::from_raw_parts(abl.buffers.as_ptr(), num_bufs);

        let mut stereo: Vec<(f32, f32)> = Vec::new();
        if ctx.non_interleaved || num_bufs >= 2 {
            let b0 = &bufs[0];
            if !b0.data.is_null() && b0.data_byte_size >= 4 {
                let n = (b0.data_byte_size as usize) / 4;
                let l_slice = std::slice::from_raw_parts(b0.data as *const f32, n);
                let r_slice = if num_bufs >= 2
                    && !bufs[1].data.is_null()
                    && (bufs[1].data_byte_size as usize) / 4 >= n
                {
                    std::slice::from_raw_parts(bufs[1].data as *const f32, n)
                } else {
                    l_slice
                };
                stereo.reserve(n);
                for i in 0..n {
                    stereo.push((l_slice[i], r_slice[i]));
                }
            }
        } else {
            let b0 = &bufs[0];
            let ch = (b0.number_channels as usize).max(1);
            if !b0.data.is_null() && b0.data_byte_size >= (ch * 4) as u32 {
                let total_f32 = (b0.data_byte_size as usize) / 4;
                let frames = total_f32 / ch;
                let slice = std::slice::from_raw_parts(b0.data as *const f32, frames * ch);
                stereo.reserve(frames);
                for f in 0..frames {
                    let l = slice[f * ch];
                    let r = if ch >= 2 { slice[f * ch + 1] } else { l };
                    stereo.push((l, r));
                }
            }
        }

        if !stereo.is_empty() {
            let rec_on = ctx.shared.recording_active.load(Ordering::Relaxed);
            if !rec_on {
                ctx.sync.rec_pushed.store(0, Ordering::Relaxed);
                push_loopback_stereo_frames(&ctx.shared, &ctx.rec_txs, &stereo);
            } else {
                // Serialize against silence pumper (uncontended whenever tap is active!)
                let _guard = ctx.sync.push_lock.try_lock();
                let expected = ctx.shared.expected_rec_frames(ctx.sample_rate);
                let pushed = ctx.sync.rec_pushed.load(Ordering::Relaxed);
                let gap_tol = (ctx.sample_rate as u64 * 60 / 1000).max(256);
                let target_before = expected.saturating_sub(stereo.len() as u64);
                if target_before > pushed + gap_tol {
                    let pad = (target_before - pushed).min(ctx.sample_rate as u64 * 2) as usize;
                    let pad_buf = vec![(0.0_f32, 0.0_f32); pad];
                    push_loopback_stereo_frames(&ctx.shared, &ctx.rec_txs, &pad_buf);
                    ctx.sync.rec_pushed.fetch_add(pad as u64, Ordering::Relaxed);
                }
                push_loopback_stereo_frames(&ctx.shared, &ctx.rec_txs, &stereo);
                ctx.sync
                    .rec_pushed
                    .fetch_add(stereo.len() as u64, Ordering::Relaxed);
            }
        }
        0
    }

    unsafe fn cf_str(s: &str) -> CFStringRef {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        CFStringCreateWithCString(
            std::ptr::null(),
            bytes.as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        )
    }

    pub struct LoopbackStream {
        tap_id: AudioObjectID,
        agg_dev_id: AudioObjectID,
        io_proc_id: AudioDeviceIOProcID,
        ctx_ptr: *mut TapCallbackCtx,
        sync: Arc<TapSync>,
        pumper_thread: Option<JoinHandle<()>>,
        destroy_tap_fn: Option<FnDestroyProcessTap>,
        pub sample_rate: u32,
    }

    // CoreAudio handles are safe to drop from the UI/main thread
    unsafe impl Send for LoopbackStream {}

    impl LoopbackStream {
        pub fn start(
            _preferred_sr: u32,
            shared: Arc<SharedAudioState>,
            rec_txs: RecTxArray,
        ) -> Result<Self, String> {
            unsafe {
                let create_sym = dlsym(
                    RTLD_DEFAULT,
                    b"AudioHardwareCreateProcessTap\0".as_ptr() as *const c_char,
                );
                let destroy_sym = dlsym(
                    RTLD_DEFAULT,
                    b"AudioHardwareDestroyProcessTap\0".as_ptr() as *const c_char,
                );
                if create_sym.is_null() || destroy_sym.is_null() {
                    return Err("PC/System Loopback requires macOS 14.2 or newer".to_string());
                }
                let create_tap: FnCreateProcessTap = std::mem::transmute(create_sym);
                let destroy_tap: FnDestroyProcessTap = std::mem::transmute(destroy_sym);

                let tap_cls = objc_getClass(b"CATapDescription\0".as_ptr() as *const c_char);
                let num_cls = objc_getClass(b"NSNumber\0".as_ptr() as *const c_char);
                let arr_cls = objc_getClass(b"NSArray\0".as_ptr() as *const c_char);
                if tap_cls.is_null() || num_cls.is_null() || arr_cls.is_null() {
                    return Err("CATapDescription unavailable (requires macOS 14.2+)".to_string());
                }

                // Translate OBAE's own PID to a CoreAudio Process AudioObjectID so we exclude our own playback!
                let mut my_pid: i32 = std::process::id() as i32;
                let mut proc_obj_id: AudioObjectID = 0;
                let mut sz = std::mem::size_of::<AudioObjectID>() as u32;
                let pid_addr = AudioObjectPropertyAddress {
                    selector: K_AUDIO_HARDWARE_PROPERTY_TRANSLATE_PID_TO_PROCESS_OBJECT,
                    scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
                    element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
                };
                let got_proc = AudioObjectGetPropertyData(
                    K_AUDIO_OBJECT_SYSTEM_OBJECT,
                    &pid_addr,
                    std::mem::size_of::<i32>() as u32,
                    &mut my_pid as *mut i32 as *const c_void,
                    &mut sz,
                    &mut proc_obj_id as *mut AudioObjectID as *mut c_void,
                ) == 0
                    && proc_obj_id != 0;

                // Build NSArray of excluded AudioObjectIDs (contains OBAE's process object if found)
                let msg_id_u32: unsafe extern "C" fn(ObjcId, ObjcSel, u32) -> ObjcId =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg_id_id: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcId) -> ObjcId =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg_id_0: unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg_void_bool: unsafe extern "C" fn(ObjcId, ObjcSel, u8) =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg_void_isize: unsafe extern "C" fn(ObjcId, ObjcSel, isize) =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let msg_void_0: unsafe extern "C" fn(ObjcId, ObjcSel) =
                    std::mem::transmute(objc_msgSend as *const c_void);

                let exclude_arr = if got_proc {
                    let sel_num =
                        sel_registerName(b"numberWithUnsignedInt:\0".as_ptr() as *const c_char);
                    let num_obj = msg_id_u32(num_cls, sel_num, proc_obj_id);
                    let sel_arr_obj =
                        sel_registerName(b"arrayWithObject:\0".as_ptr() as *const c_char);
                    msg_id_id(arr_cls, sel_arr_obj, num_obj)
                } else {
                    let sel_arr = sel_registerName(b"array\0".as_ptr() as *const c_char);
                    msg_id_0(arr_cls, sel_arr)
                };

                // [[CATapDescription alloc] initStereoGlobalTapButExcludeProcesses:exclude_arr]
                let sel_alloc = sel_registerName(b"alloc\0".as_ptr() as *const c_char);
                let sel_init = sel_registerName(
                    b"initStereoGlobalTapButExcludeProcesses:\0".as_ptr() as *const c_char,
                );
                let tap_desc = msg_id_id(msg_id_0(tap_cls, sel_alloc), sel_init, exclude_arr);
                if tap_desc.is_null() {
                    return Err("Failed to initialize CATapDescription".to_string());
                }

                // Keep system speakers unmuted (CATapUnmuted = 0) and keep tap private
                // Note: CATapDescription's ObjC setter is `setPrivate:` (NOT `setPrivateTap:`)!
                let msg_bool_sel: unsafe extern "C" fn(ObjcId, ObjcSel, ObjcSel) -> u8 =
                    std::mem::transmute(objc_msgSend as *const c_void);
                let sel_responds =
                    sel_registerName(b"respondsToSelector:\0".as_ptr() as *const c_char);

                let sel_mute = sel_registerName(b"setMuteBehavior:\0".as_ptr() as *const c_char);
                if msg_bool_sel(tap_desc, sel_responds, sel_mute) != 0 {
                    msg_void_isize(tap_desc, sel_mute, 0);
                }
                let sel_priv = sel_registerName(b"setPrivate:\0".as_ptr() as *const c_char);
                if msg_bool_sel(tap_desc, sel_responds, sel_priv) != 0 {
                    msg_void_bool(tap_desc, sel_priv, 1);
                }

                // Extract tap UUID NSString (toll-free bridged to CFStringRef)
                let sel_uuid = sel_registerName(b"UUID\0".as_ptr() as *const c_char);
                let sel_uuid_str = sel_registerName(b"UUIDString\0".as_ptr() as *const c_char);
                let uuid_obj = msg_id_0(tap_desc, sel_uuid);
                let tap_uuid_cf: CFStringRef = msg_id_0(uuid_obj, sel_uuid_str) as CFStringRef;

                let mut tap_id: AudioObjectID = 0;
                let st_tap = create_tap(tap_desc, &mut tap_id);
                if st_tap != 0 || tap_id == 0 {
                    let sel_rel = sel_registerName(b"release\0".as_ptr() as *const c_char);
                    msg_void_0(tap_desc, sel_rel);
                    return Err(format!(
                        "macOS System Audio Loopback error ({}) — allow System Audio Recording in macOS Privacy & Security",
                        st_tap
                    ));
                }

                // Create private Aggregate Device attached to this tap (using CFNumber(1) per CoreAudio headers)
                let one_i32: i32 = 1;
                let cf_one = CFNumberCreate(
                    std::ptr::null(),
                    K_CF_NUMBER_SINT32_TYPE,
                    &one_i32 as *const i32 as *const c_void,
                );
                let uid_str = format!(
                    "rs.radiobeograd.tinydaw.loopback.{}.{}",
                    std::process::id(),
                    AGG_COUNTER.fetch_add(1, Ordering::Relaxed)
                );
                let k_uid = cf_str("uid");
                let k_drift = cf_str("drift");
                let subtap_keys = [k_uid as CFTypeRef, k_drift as CFTypeRef];
                let subtap_vals = [tap_uuid_cf as CFTypeRef, cf_one];
                let subtap_dict = CFDictionaryCreate(
                    std::ptr::null(),
                    subtap_keys.as_ptr(),
                    subtap_vals.as_ptr(),
                    2,
                    &kCFTypeDictionaryKeyCallBacks,
                    &kCFTypeDictionaryValueCallBacks,
                );
                let tap_list_vals = [subtap_dict as CFTypeRef];
                let tap_list = CFArrayCreate(
                    std::ptr::null(),
                    tap_list_vals.as_ptr(),
                    1,
                    &kCFTypeArrayCallBacks,
                );

                let k_name = cf_str("name");
                let v_name = cf_str("TinyDAW Loopback");
                let v_uid = cf_str(&uid_str);
                let k_private = cf_str("private");
                let k_taps = cf_str("taps");
                let k_autostart = cf_str("tapautostart");

                let agg_keys = [
                    k_name as CFTypeRef,
                    k_uid as CFTypeRef,
                    k_private as CFTypeRef,
                    k_taps as CFTypeRef,
                    k_autostart as CFTypeRef,
                ];
                let agg_vals = [
                    v_name as CFTypeRef,
                    v_uid as CFTypeRef,
                    cf_one,
                    tap_list as CFTypeRef,
                    cf_one,
                ];
                let agg_dict = CFDictionaryCreate(
                    std::ptr::null(),
                    agg_keys.as_ptr(),
                    agg_vals.as_ptr(),
                    5,
                    &kCFTypeDictionaryKeyCallBacks,
                    &kCFTypeDictionaryValueCallBacks,
                );

                let mut agg_dev_id: AudioObjectID = 0;
                let st_agg = AudioHardwareCreateAggregateDevice(agg_dict, &mut agg_dev_id);

                // Release temporary CF objects & CATapDescription
                CFRelease(agg_dict);
                CFRelease(tap_list);
                CFRelease(subtap_dict);
                CFRelease(cf_one);
                CFRelease(k_uid);
                CFRelease(k_drift);
                CFRelease(k_name);
                CFRelease(v_name);
                CFRelease(v_uid);
                CFRelease(k_private);
                CFRelease(k_taps);
                CFRelease(k_autostart);
                let sel_rel = sel_registerName(b"release\0".as_ptr() as *const c_char);
                msg_void_0(tap_desc, sel_rel);

                if st_agg != 0 || agg_dev_id == 0 {
                    let _ = destroy_tap(tap_id);
                    return Err(format!(
                        "CoreAudio Aggregate Tap device failed (OSStatus {})",
                        st_agg
                    ));
                }

                // Query aggregate tap stream format (sample rate & interleaved vs non-interleaved)
                let mut asbd = AudioStreamBasicDescription::default();
                let mut asbd_sz = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
                let fmt_addr = AudioObjectPropertyAddress {
                    selector: K_AUDIO_DEVICE_PROPERTY_STREAM_FORMAT,
                    scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
                    element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
                };
                let got_fmt = AudioObjectGetPropertyData(
                    agg_dev_id,
                    &fmt_addr,
                    0,
                    std::ptr::null(),
                    &mut asbd_sz,
                    &mut asbd as *mut AudioStreamBasicDescription as *mut c_void,
                ) == 0;
                let sr = if got_fmt && asbd.sample_rate >= 8000.0 {
                    asbd.sample_rate.round() as u32
                } else {
                    48000
                };
                let non_interleaved =
                    got_fmt && (asbd.format_flags & K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED) != 0;

                let sync = Arc::new(TapSync {
                    base: Instant::now(),
                    last_io_ns: AtomicU64::new(0),
                    rec_pushed: AtomicU64::new(0),
                    push_lock: parking_lot::Mutex::new(()),
                    stop: AtomicBool::new(false),
                });

                let ctx = Box::new(TapCallbackCtx {
                    shared: shared.clone(),
                    rec_txs: rec_txs.clone(),
                    sync: sync.clone(),
                    sample_rate: sr,
                    non_interleaved,
                });
                let ctx_ptr = Box::into_raw(ctx);

                let mut io_proc_id: AudioDeviceIOProcID = std::ptr::null_mut();
                let st_io = AudioDeviceCreateIOProcID(
                    agg_dev_id,
                    tap_io_proc,
                    ctx_ptr as *mut c_void,
                    &mut io_proc_id,
                );
                if st_io != 0 || io_proc_id.is_null() {
                    let _ = Box::from_raw(ctx_ptr);
                    let _ = AudioHardwareDestroyAggregateDevice(agg_dev_id);
                    let _ = destroy_tap(tap_id);
                    return Err(format!("AudioDeviceCreateIOProcID failed ({})", st_io));
                }

                let st_start = AudioDeviceStart(agg_dev_id, io_proc_id);
                if st_start != 0 {
                    let _ = AudioDeviceDestroyIOProcID(agg_dev_id, io_proc_id);
                    let _ = Box::from_raw(ctx_ptr);
                    let _ = AudioHardwareDestroyAggregateDevice(agg_dev_id);
                    let _ = destroy_tap(tap_id);
                    return Err(format!("AudioDeviceStart failed ({})", st_start));
                }

                // Background silence-clock sync thread: while recording with NO other Mac app
                // producing audio yet, CoreAudio Process Tap waits idle — this thread keeps
                // exact silence frames locked 1:1 to the master Playhead (never running ahead!).
                let sync_bg = sync.clone();
                let shared_bg = shared;
                let rec_txs_bg = rec_txs;
                let pumper_thread = std::thread::Builder::new()
                    .name("tinydaw-macos-loopback-sync".to_string())
                    .spawn(move || {
                        let mut silence_buf: Vec<(f32, f32)> = Vec::with_capacity(2048);
                        while !sync_bg.stop.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(20));
                            if sync_bg.stop.load(Ordering::Relaxed) {
                                break;
                            }
                            if !shared_bg.recording_active.load(Ordering::Relaxed) {
                                sync_bg.rec_pushed.store(0, Ordering::Relaxed);
                                continue;
                            }
                            let now_ns = sync_bg.now_ns();
                            let last_io = sync_bg.last_io_ns.load(Ordering::Relaxed);
                            // Only synthesize silence when CoreAudio tap hasn't delivered for >60ms
                            if last_io == 0 || now_ns.saturating_sub(last_io) > 60_000_000 {
                                let _guard = sync_bg.push_lock.lock();
                                // Re-verify after acquiring lock so we never double-push with tap_io_proc
                                let now2 = sync_bg.now_ns();
                                let last2 = sync_bg.last_io_ns.load(Ordering::Relaxed);
                                if !shared_bg.recording_active.load(Ordering::Relaxed)
                                    || (last2 != 0 && now2.saturating_sub(last2) <= 60_000_000)
                                {
                                    continue;
                                }
                                let expected = shared_bg.expected_rec_frames(sr);
                                let pushed = sync_bg.rec_pushed.load(Ordering::Relaxed);
                                if expected > pushed {
                                    let need = (expected - pushed)
                                        .min((sr as u64 / 5).max(512)) as usize;
                                    silence_buf.clear();
                                    silence_buf.resize(need, (0.0, 0.0));
                                    push_loopback_stereo_frames(
                                        &shared_bg,
                                        &rec_txs_bg,
                                        &silence_buf,
                                    );
                                    sync_bg.rec_pushed.fetch_add(need as u64, Ordering::Relaxed);
                                }
                            }
                        }
                    })
                    .ok();

                Ok(Self {
                    tap_id,
                    agg_dev_id,
                    io_proc_id,
                    ctx_ptr,
                    sync,
                    pumper_thread,
                    destroy_tap_fn: Some(destroy_tap),
                    sample_rate: sr,
                })
            }
        }
    }

    impl Drop for LoopbackStream {
        fn drop(&mut self) {
            self.sync.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.pumper_thread.take() {
                let _ = h.join();
            }
            unsafe {
                let _ = AudioDeviceStop(self.agg_dev_id, self.io_proc_id);
                let _ = AudioDeviceDestroyIOProcID(self.agg_dev_id, self.io_proc_id);
                let _ = AudioHardwareDestroyAggregateDevice(self.agg_dev_id);
                if let Some(destroy) = self.destroy_tap_fn {
                    let _ = destroy(self.tap_id);
                }
                if !self.ctx_ptr.is_null() {
                    let _ = Box::from_raw(self.ctx_ptr);
                    self.ctx_ptr = std::ptr::null_mut();
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod platform {
    use super::RecTxArray;
    use crate::audio::SharedAudioState;
    use std::sync::Arc;

    pub struct LoopbackStream {
        pub sample_rate: u32,
    }

    impl LoopbackStream {
        pub fn start(
            _preferred_sr: u32,
            _shared: Arc<SharedAudioState>,
            _rec_txs: RecTxArray,
        ) -> Result<Self, String> {
            Err("PC Loopback is supported on Windows 10/11 and macOS 14.2+".to_string())
        }
    }
}

pub use platform::LoopbackStream;

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use rtrb::RingBuffer;

    #[test]
    #[ignore = "live macOS CoreAudio Process Tap smoke test (run with --ignored)"]
    fn test_macos_loopback_tap_starts_or_errors_cleanly_without_crash() {
        let shared = Arc::new(SharedAudioState::new());
        let rec_txs: RecTxArray = Arc::new(std::array::from_fn(|_| {
            let (tx, _rx) = RingBuffer::<(f32, f32)>::new(1024);
            Mutex::new(tx)
        }));
        match LoopbackStream::start(48000, shared, rec_txs) {
            Ok(stream) => {
                eprintln!("macOS CoreAudio Process Tap started cleanly at {} Hz!", stream.sample_rate);
                assert!(stream.sample_rate >= 8000);
                drop(stream);
            }
            Err(e) => {
                eprintln!("macOS CoreAudio Process Tap returned clean error (no crash): {}", e);
            }
        }
    }
}
