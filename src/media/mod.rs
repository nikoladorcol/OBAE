use crate::model::AudioBuffer;
use rubato::{FftFixedIn, Resampler};
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Decode any supported audio file (WAV, MP3, MP2, AIFF, CAF, M4A/AAC, ALAC, FLAC, OGG)
/// and resample cleanly to `target_sample_rate`.
pub fn load_audio_file(
    path: &Path,
    id: u64,
    target_sample_rate: u32,
) -> Result<AudioBuffer, String> {
    let file = File::open(path).map_err(|e| format!("Cannot open {}: {}", path.display(), e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(&ext.to_lowercase());
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Unsupported audio format for {}: {}", path.display(), e))?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        .ok_or_else(|| format!("No audio track found in {}", path.display()))?;

    let track_id = track.id;
    let src_sr = track
        .codec_params
        .sample_rate
        .ok_or_else(|| "Unknown sample rate in audio file".to_string())?;
    let src_channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(2);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Cannot create audio decoder: {}", e))?;

    let mut left: Vec<f32> = Vec::new();
    let mut right: Vec<f32> = Vec::new();
    let mut detected_channels = src_channels;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(format!("Read error: {}", e)),
        };

        if packet.track_id() != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let ch = spec.channels.count().max(1);
                detected_channels = ch;
                let frames = decoded.frames();
                let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                sample_buf.copy_interleaved_ref(decoded);
                let interleaved = sample_buf.samples();

                if ch == 1 {
                    left.extend_from_slice(&interleaved[..frames]);
                } else {
                    left.reserve(frames);
                    right.reserve(frames);
                    for frame in interleaved.chunks_exact(ch) {
                        left.push(frame[0]);
                        right.push(frame[1]);
                    }
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(_)) => break,
            Err(e) => return Err(format!("Decode error: {}", e)),
        }
    }

    let is_stereo = detected_channels >= 2 && !right.is_empty();
    let (final_left, final_right) = if src_sr != target_sample_rate && !left.is_empty() {
        resample_audio(left, if is_stereo { Some(right) } else { None }, src_sr, target_sample_rate)?
    } else {
        (left, if is_stereo { Some(right) } else { None })
    };

    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Clip")
        .to_string();

    Ok(AudioBuffer::new(
        id,
        name,
        target_sample_rate,
        final_left,
        final_right,
    ))
}

/// High-quality FFT resampling using `rubato`.
pub fn resample_audio(
    left: Vec<f32>,
    right: Option<Vec<f32>>,
    src_sr: u32,
    dst_sr: u32,
) -> Result<(Vec<f32>, Option<Vec<f32>>), String> {
    if src_sr == dst_sr || left.is_empty() {
        return Ok((left, right));
    }

    let is_stereo = right.is_some();
    let channels = if is_stereo { 2 } else { 1 };
    let chunk_size = 1024;

    let mut resampler = FftFixedIn::<f32>::new(
        src_sr as usize,
        dst_sr as usize,
        chunk_size,
        2,
        channels,
    )
    .map_err(|e| format!("Resampler init error: {}", e))?;

    let expected_len = ((left.len() as f64) * (dst_sr as f64 / src_sr as f64)).ceil() as usize;
    let mut out_left = Vec::with_capacity(expected_len + chunk_size);
    let mut out_right = if is_stereo {
        Vec::with_capacity(expected_len + chunk_size)
    } else {
        Vec::new()
    };

    let total_in = left.len();
    let right_slice = right.as_deref();
    let mut pos = 0;

    while pos < total_in {
        let frames_needed = resampler.input_frames_next();
        let available = total_in - pos;
        let take = available.min(frames_needed);

        let mut in_l = vec![0.0_f32; frames_needed];
        in_l[..take].copy_from_slice(&left[pos..pos + take]);

        let wave_in: Vec<Vec<f32>> = if let Some(rs) = right_slice {
            let mut in_r = vec![0.0_f32; frames_needed];
            let r_take = take.min(rs.len().saturating_sub(pos));
            if r_take > 0 {
                in_r[..r_take].copy_from_slice(&rs[pos..pos + r_take]);
            }
            vec![in_l, in_r]
        } else {
            vec![in_l]
        };

        let wave_out = resampler
            .process(&wave_in, None)
            .map_err(|e| format!("Resample error: {}", e))?;

        out_left.extend_from_slice(&wave_out[0]);
        if is_stereo {
            out_right.extend_from_slice(&wave_out[1]);
        }

        pos += take;
    }

    // Trim trailing padding to exact expected output length
    if out_left.len() > expected_len {
        out_left.truncate(expected_len);
    }
    if is_stereo && out_right.len() > expected_len {
        out_right.truncate(expected_len);
    }

    Ok((out_left, if is_stereo { Some(out_right) } else { None }))
}

/// Supported export container / codec formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExportFormat {
    Wav,
    Mp3,
    #[cfg(target_os = "macos")]
    Aiff,
    #[cfg(target_os = "macos")]
    M4a,
    #[cfg(target_os = "macos")]
    Caf,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Wav => "wav",
            ExportFormat::Mp3 => "mp3",
            #[cfg(target_os = "macos")]
            ExportFormat::Aiff => "aiff",
            #[cfg(target_os = "macos")]
            ExportFormat::M4a => "m4a",
            #[cfg(target_os = "macos")]
            ExportFormat::Caf => "caf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::Wav => "WAV (PCM)",
            ExportFormat::Mp3 => "MP3 (MPEG Layer III)",
            #[cfg(target_os = "macos")]
            ExportFormat::Aiff => "Apple AIFF",
            #[cfg(target_os = "macos")]
            ExportFormat::M4a => "Apple M4A (AAC)",
            #[cfg(target_os = "macos")]
            ExportFormat::Caf => "Apple CAF",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WavBitDepth {
    Int16,
    Int24,
    Float32,
}

impl WavBitDepth {
    pub fn label(self) -> &'static str {
        match self {
            WavBitDepth::Int16 => "16-bit PCM",
            WavBitDepth::Int24 => "24-bit PCM",
            WavBitDepth::Float32 => "32-bit Float",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExportChannels {
    KeepOriginal,
    Stereo,
    Mono,
}

impl ExportChannels {
    pub fn label(self) -> &'static str {
        match self {
            ExportChannels::KeepOriginal => "Original (Auto)",
            ExportChannels::Stereo => "Stereo",
            ExportChannels::Mono => "Mono (Mixdown)",
        }
    }
}

/// Configurable broadcast export settings.
/// Default: **WAV 48 kHz / 24-bit PCM**, preserving clip's original Mono/Stereo layout.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub sample_rate: u32,
    pub wav_bit_depth: WavBitDepth,
    pub mp3_bitrate_kbps: u16,
    pub channels: ExportChannels,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Wav,
            sample_rate: 48000,
            wav_bit_depth: WavBitDepth::Int24,
            mp3_bitrate_kbps: 320,
            channels: ExportChannels::KeepOriginal,
        }
    }
}

/// Prepare channel layout & sample rate and export `buffer` according to `ExportOptions`.
pub fn export_audio(path: &Path, buffer: &AudioBuffer, opts: &ExportOptions) -> Result<(), String> {
    export_audio_progress(path, buffer, opts, None)
}

/// Same as `export_audio`, updating `progress` (`0..=1000`) live on a background thread
/// so long files display a smooth progress bar in the bottom status bar!
pub fn export_audio_progress(
    path: &Path,
    buffer: &AudioBuffer,
    opts: &ExportOptions,
    progress: Option<&Arc<AtomicU32>>,
) -> Result<(), String> {
    let set_prog = |v: u32| {
        if let Some(p) = progress {
            p.store(v.min(1000), Ordering::Relaxed);
        }
    };
    set_prog(20);

    // 1. Channel layout conversion
    let (ch_left, ch_right): (Vec<f32>, Option<Vec<f32>>) = match opts.channels {
        ExportChannels::KeepOriginal => (buffer.left.clone(), buffer.right.clone()),
        ExportChannels::Stereo => {
            let r = buffer
                .right
                .clone()
                .unwrap_or_else(|| buffer.left.clone());
            (buffer.left.clone(), Some(r))
        }
        ExportChannels::Mono => {
            if let Some(ref rv) = buffer.right {
                let mono = buffer
                    .left
                    .iter()
                    .enumerate()
                    .map(|(i, &l)| 0.5 * (l + rv.get(i).copied().unwrap_or(0.0)))
                    .collect();
                (mono, None)
            } else {
                (buffer.left.clone(), None)
            }
        }
    };
    set_prog(80);

    // 2. Target sample rate (MP3 max is 48 kHz)
    let target_sr = match opts.format {
        ExportFormat::Mp3 => opts.sample_rate.min(48000),
        _ => opts.sample_rate,
    };

    let (final_l, final_r) = if buffer.sample_rate != target_sr && !ch_left.is_empty() {
        resample_audio(ch_left, ch_right, buffer.sample_rate, target_sr)?
    } else {
        (ch_left, ch_right)
    };
    set_prog(200);

    let prepared = AudioBuffer::new(buffer.id, buffer.name.clone(), target_sr, final_l, final_r);
    set_prog(250);

    // 3. Write requested format
    let res = match opts.format {
        ExportFormat::Wav => {
            export_wav_depth_progress(path, &prepared, opts.wav_bit_depth, progress, 250, 990)
        }
        ExportFormat::Mp3 => {
            export_mp3_progress(path, &prepared, opts.mp3_bitrate_kbps, progress, 250, 990)
        }
        #[cfg(target_os = "macos")]
        ExportFormat::Aiff => {
            set_prog(450);
            export_apple_format(path, &prepared, "aiff")
        }
        #[cfg(target_os = "macos")]
        ExportFormat::M4a => {
            set_prog(450);
            export_apple_format(path, &prepared, "m4a")
        }
        #[cfg(target_os = "macos")]
        ExportFormat::Caf => {
            set_prog(450);
            export_apple_format(path, &prepared, "caf")
        }
    };
    if res.is_ok() {
        set_prog(1000);
    }
    res
}

/// Export an `AudioBuffer` as 16-bit PCM, 24-bit PCM, or 32-bit IEEE Float WAV.
pub fn export_wav_depth(
    path: &Path,
    buffer: &AudioBuffer,
    depth: WavBitDepth,
) -> Result<(), String> {
    export_wav_depth_progress(path, buffer, depth, None, 0, 1000)
}

fn export_wav_depth_progress(
    path: &Path,
    buffer: &AudioBuffer,
    depth: WavBitDepth,
    progress: Option<&Arc<AtomicU32>>,
    p_start: u32,
    p_end: u32,
) -> Result<(), String> {
    let channels: u16 = if buffer.is_stereo() { 2 } else { 1 };
    let (bits_per_sample, sample_format) = match depth {
        WavBitDepth::Int16 => (16, hound::SampleFormat::Int),
        WavBitDepth::Int24 => (24, hound::SampleFormat::Int),
        WavBitDepth::Float32 => (32, hound::SampleFormat::Float),
    };
    let spec = hound::WavSpec {
        channels,
        sample_rate: buffer.sample_rate,
        bits_per_sample,
        sample_format,
    };

    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| format!("Cannot create WAV {}: {}", path.display(), e))?;

    let total = buffer.left.len().max(1);
    let span = p_end.saturating_sub(p_start) as u64;
    let update_p = |i: usize| {
        if let Some(p) = progress {
            if (i & 0x3FFF) == 0 {
                let v = p_start + ((i as u64 * span) / total as u64) as u32;
                p.store(v.min(p_end), Ordering::Relaxed);
            }
        }
    };

    match depth {
        WavBitDepth::Int16 => {
            for i in 0..buffer.left.len() {
                update_p(i);
                let l = (buffer.left[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
                writer
                    .write_sample(l)
                    .map_err(|e| format!("WAV write error: {}", e))?;
                if let Some(ref rv) = buffer.right {
                    let r =
                        (rv.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0).round()
                            as i16;
                    writer
                        .write_sample(r)
                        .map_err(|e| format!("WAV write error: {}", e))?;
                }
            }
        }
        WavBitDepth::Int24 => {
            for i in 0..buffer.left.len() {
                update_p(i);
                let l = (buffer.left[i].clamp(-1.0, 1.0) * 8388607.0).round() as i32;
                writer
                    .write_sample(l)
                    .map_err(|e| format!("WAV write error: {}", e))?;
                if let Some(ref rv) = buffer.right {
                    let r = (rv.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 8388607.0)
                        .round() as i32;
                    writer
                        .write_sample(r)
                        .map_err(|e| format!("WAV write error: {}", e))?;
                }
            }
        }
        WavBitDepth::Float32 => {
            for i in 0..buffer.left.len() {
                update_p(i);
                writer
                    .write_sample(buffer.left[i])
                    .map_err(|e| format!("WAV write error: {}", e))?;
                if let Some(ref rv) = buffer.right {
                    writer
                        .write_sample(rv.get(i).copied().unwrap_or(0.0))
                        .map_err(|e| format!("WAV write error: {}", e))?;
                }
            }
        }
    }

    writer
        .finalize()
        .map_err(|e| format!("WAV finalize error: {}", e))?;
    if let Some(p) = progress {
        p.store(p_end, Ordering::Relaxed);
    }
    Ok(())
}

/// Export an `AudioBuffer` as 16-bit or 24-bit PCM WAV.
pub fn export_wav(path: &Path, buffer: &AudioBuffer, bits_per_sample: u16) -> Result<(), String> {
    let depth = if bits_per_sample == 16 {
        WavBitDepth::Int16
    } else {
        WavBitDepth::Int24
    };
    export_wav_depth(path, buffer, depth)
}

/// Export an `AudioBuffer` as MP3 using pure-Rust `shine-rs` (broadcast-grade 192/256/320 kbps).
pub fn export_mp3(path: &Path, buffer: &AudioBuffer, bitrate_kbps: u16) -> Result<(), String> {
    export_mp3_progress(path, buffer, bitrate_kbps, None, 0, 1000)
}

fn export_mp3_progress(
    path: &Path,
    buffer: &AudioBuffer,
    bitrate_kbps: u16,
    progress: Option<&Arc<AtomicU32>>,
    p_start: u32,
    p_end: u32,
) -> Result<(), String> {
    use shine_rs::{encode_pcm_to_mp3, Mp3EncoderConfig, StereoMode};
    use std::io::Write;

    let set_p = |frac: f32| {
        if let Some(p) = progress {
            let v = p_start + ((p_end.saturating_sub(p_start)) as f32 * frac.clamp(0.0, 1.0)) as u32;
            p.store(v.min(p_end), Ordering::Relaxed);
        }
    };

    let (left, right, sr) = if buffer.sample_rate > 48000 {
        let (l, r) = resample_audio(
            buffer.left.clone(),
            buffer.right.clone(),
            buffer.sample_rate,
            48000,
        )?;
        (l, r, 48000)
    } else {
        (buffer.left.clone(), buffer.right.clone(), buffer.sample_rate)
    };
    set_p(0.15);

    let is_stereo = right.is_some();
    let channels: u8 = if is_stereo { 2 } else { 1 };
    let stereo_mode = if is_stereo {
        StereoMode::Stereo
    } else {
        StereoMode::Mono
    };

    let mut pcm = Vec::with_capacity(left.len() * channels as usize);
    if let Some(ref rv) = right {
        for i in 0..left.len() {
            let l = (left[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
            let r = (rv.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0).round() as i16;
            pcm.push(l);
            pcm.push(r);
        }
    } else {
        for &s in &left {
            pcm.push((s.clamp(-1.0, 1.0) * 32767.0).round() as i16);
        }
    }
    set_p(0.35);

    let cfg = Mp3EncoderConfig {
        sample_rate: sr,
        bitrate: (bitrate_kbps as u32).clamp(64, 320),
        channels,
        stereo_mode,
        copyright: false,
        original: true,
    };

    let mp3_out =
        encode_pcm_to_mp3(cfg, &pcm).map_err(|e| format!("MP3 encode error: {:?}", e))?;
    set_p(0.92);

    let mut file = File::create(path)
        .map_err(|e| format!("Cannot create MP3 {}: {}", path.display(), e))?;
    file.write_all(&mp3_out)
        .map_err(|e| format!("MP3 write error: {}", e))?;
    set_p(1.0);
    Ok(())
}

/// Export to Apple formats (.m4a AAC, .aiff 24-bit, .caf) on macOS via built-in `afconvert`.
#[cfg(target_os = "macos")]
pub fn export_apple_format(path: &Path, buffer: &AudioBuffer, ext: &str) -> Result<(), String> {
    let tmp_wav = std::env::temp_dir().join(format!("obae_export_{}.wav", buffer.id));
    export_wav(&tmp_wav, buffer, 24)?;

    let (fmt, data_fmt) = match ext {
        "m4a" => ("m4af", "aac"),
        "aif" | "aiff" => ("AIFF", "BEI24"),
        "caf" => ("caff", "LEI24"),
        _ => ("WAVE", "LEI24"),
    };

    let status = std::process::Command::new("/usr/bin/afconvert")
        .args(["-f", fmt, "-d", data_fmt])
        .arg(&tmp_wav)
        .arg(path)
        .status()
        .map_err(|e| format!("Failed to invoke afconvert: {}", e))?;

    let _ = std::fs::remove_file(&tmp_wav);
    if !status.success() {
        return Err(format!("afconvert failed with status {}", status));
    }
    Ok(())
}
