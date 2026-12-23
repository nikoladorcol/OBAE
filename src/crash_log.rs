use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_RECENT_ACTIONS: usize = 40;

struct FlightRecorder {
    started_at: Instant,
    actions: VecDeque<String>,
}

static RECORDER: OnceLock<Mutex<FlightRecorder>> = OnceLock::new();

fn recorder() -> &'static Mutex<FlightRecorder> {
    RECORDER.get_or_init(|| {
        Mutex::new(FlightRecorder {
            started_at: Instant::now(),
            actions: VecDeque::with_capacity(MAX_RECENT_ACTIONS),
        })
    })
}

/// Record a lightweight breadcrumb of the latest user/app actions in RAM (zero disk I/O until a crash).
pub fn record_action(action: impl AsRef<str>) {
    let mut rec = recorder().lock();
    let elapsed = rec.started_at.elapsed().as_secs_f32();
    if rec.actions.len() >= MAX_RECENT_ACTIONS {
        rec.actions.pop_front();
    }
    rec.actions
        .push_back(format!("[+{:>7.2}s] {}", elapsed, action.as_ref()));
}

fn snapshot_recent_actions() -> Vec<String> {
    if let Some(lock) = RECORDER.get() {
        if let Some(rec) = lock.try_lock() {
            return rec.actions.iter().cloned().collect();
        }
    }
    Vec::new()
}

/// Cross-platform writable directory for TinyDAW crash logs:
/// - macOS:   `~/Library/Application Support/TinyDAW/logs`
/// - Windows: `%LOCALAPPDATA%\TinyDAW\logs`
/// - Linux:   `$XDG_DATA_HOME/tinydaw/logs` or `~/.local/share/tinydaw/logs`
pub fn logs_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("TinyDAW")
                .join("logs");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("TinyDAW").join("logs");
        }
        if let Ok(roaming) = std::env::var("APPDATA") {
            return PathBuf::from(roaming).join("TinyDAW").join("logs");
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("tinydaw").join("logs");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("tinydaw")
                .join("logs");
        }
    }
    std::env::temp_dir().join("TinyDAW_logs")
}

/// Count saved `crash_*.log` files currently in `logs_dir()`.
pub fn count_crash_logs() -> usize {
    let Ok(rd) = std::fs::read_dir(logs_dir()) else {
        return 0;
    };
    rd.filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .map(|n| n.starts_with("crash_") && n.ends_with(".log"))
                .unwrap_or(false)
        })
        .count()
}

/// Ensure `logs_dir()` exists and open it in Finder / Explorer / file manager.
pub fn open_logs_folder() -> Result<PathBuf, String> {
    let dir = logs_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Cannot create logs folder {}: {}", dir.display(), e))?;

    #[cfg(target_os = "macos")]
    let res = std::process::Command::new("open").arg(&dir).spawn();
    #[cfg(target_os = "windows")]
    let res = std::process::Command::new("explorer").arg(&dir).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let res = std::process::Command::new("xdg-open").arg(&dir).spawn();

    res.map_err(|e| format!("Cannot open folder {}: {}", dir.display(), e))?;
    Ok(dir)
}

fn format_crash_report(
    thread_name: &str,
    payload: &str,
    location: &str,
    backtrace: &str,
    recent_actions: &[String],
) -> String {
    let unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut out = String::with_capacity(4096);
    out.push_str("=== TinyDAW Crash Report ===\n");
    out.push_str(&format!("Version:   TinyDAW {}\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!(
        "Platform:  {} / {}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    out.push_str(&format!("Timestamp: {} (unix epoch seconds)\n", unix_secs));
    out.push_str(&format!("PID:       {}\n", std::process::id()));
    out.push_str(&format!("Thread:    {}\n", thread_name));
    out.push_str(&format!("Location:  {}\n", location));
    out.push_str(&format!("Message:   {}\n\n", payload));

    out.push_str("=== Recent Actions (newest last) ===\n");
    if recent_actions.is_empty() {
        out.push_str("(none recorded)\n");
    } else {
        for act in recent_actions {
            out.push_str(act);
            out.push('\n');
        }
    }
    out.push('\n');

    out.push_str("=== Backtrace ===\n");
    out.push_str(backtrace);
    out.push('\n');
    out
}

/// Install a global Rust panic hook so EVERY panic on ANY thread writes a full crash report
/// (with backtrace + recent user actions) to `logs_dir()/crash_<ts>.log` and `latest_crash.log`.
pub fn install_panic_hook() {
    // Initialize recorder start clock immediately at app launch
    let _ = recorder();
    record_action("AppStart");

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("<unnamed>");

        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };

        let location = if let Some(loc) = info.location() {
            format!("{}:{}:{}", loc.file(), loc.line(), loc.column())
        } else {
            "<unknown location>".to_string()
        };

        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let recent = snapshot_recent_actions();
        let report = format_crash_report(thread_name, &payload, &location, &bt, &recent);

        let dir = logs_dir();
        if std::fs::create_dir_all(&dir).is_ok() {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let filename = format!("crash_{}_{}.log", stamp, std::process::id());
            let _ = std::fs::write(dir.join(&filename), &report);
            let _ = std::fs::write(dir.join("latest_crash.log"), &report);
        }

        eprintln!("{}", report);
        prev_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flight_recorder_caps_and_formats_crash_report() {
        for i in 0..55 {
            record_action(format!("TestAction_{}", i));
        }
        let snap = snapshot_recent_actions();
        assert_eq!(snap.len(), MAX_RECENT_ACTIONS);
        assert!(snap.last().unwrap().contains("TestAction_54"));

        let report = format_crash_report(
            "main",
            "index out of bounds: the len is 2 but the index is 3",
            "src/ui/timeline.rs:123:5",
            "0: tinydaw::test_frame",
            &snap[snap.len().saturating_sub(3)..],
        );
        assert!(report.contains("TinyDAW Crash Report"));
        assert!(report.contains("index out of bounds"));
        assert!(report.contains("src/ui/timeline.rs:123:5"));
        assert!(report.contains("TestAction_54"));
    }
}
