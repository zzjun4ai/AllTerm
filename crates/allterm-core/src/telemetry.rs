use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static LOG_MUTEX: Mutex<()> = Mutex::new(());

/// Install a panic hook that writes crash diagnostics into `<logs_dir>/crash-<ts>.log`.
pub fn install_panic_hook(logs_dir: PathBuf) {
    let _ = fs::create_dir_all(&logs_dir);
    let _ = LOG_DIR.set(logs_dir.clone());
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let crash_path = logs_dir.join(format!("crash-{ts}.log"));
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic payload>");
        let backtrace = std::backtrace::Backtrace::force_capture();
        let report = format!(
            "AllTerm Crash Report\nTimestamp: {ts}\nLocation: {location}\nMessage: {payload}\n\nBacktrace:\n{backtrace}\n"
        );
        let _ = fs::write(&crash_path, report);
        prev(info);
    }));
}

/// Initialize daily rolling log directory and prune logs older than `retain_days`.
pub fn init_logging(logs_dir: &Path, retain_days: u64) {
    let _ = fs::create_dir_all(logs_dir);
    let _ = LOG_DIR.set(logs_dir.to_path_buf());
    prune_old_logs(logs_dir, retain_days);
    log_line("INFO", "AllTerm logger initialized");
}

/// Append a timestamped line to the current day's rolling log file.
pub fn log_line(level: &str, message: &str) {
    let Some(dir) = LOG_DIR.get() else {
        return;
    };
    let _guard = LOG_MUTEX.lock().ok();
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day = secs / 86_400;
    let file_path = dir.join(format!("allterm-day-{day}.log"));
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(file_path) {
        let _ = writeln!(file, "[{secs}] [{level}] {message}");
    }
}

/// Remove rolling/crash log files older than `retain_days`.
pub fn prune_old_logs(logs_dir: &Path, retain_days: u64) {
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(retain_days.max(1) * 86_400))
        .unwrap_or(UNIX_EPOCH);
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                if modified < cutoff {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

/// Single-instance file lock held for the lifetime of the process (`state/app.lock`).
pub struct SingleInstanceGuard {
    _file: File,
    path: PathBuf,
}

impl SingleInstanceGuard {
    /// Attempt to acquire an exclusive lock on `lock_path`.
    /// Returns `Ok(Some(guard))` if acquired, or `Ok(None)` if another instance holds it.
    pub fn try_acquire(lock_path: &Path) -> crate::store::Result<Option<Self>> {
        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // share_mode(0) grants exclusive OS-level access while the handle is open.
            match OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .share_mode(0)
                .open(lock_path)
            {
                Ok(mut file) => {
                    let _ = file.set_len(0);
                    let _ = write!(file, "{}", std::process::id());
                    Ok(Some(Self {
                        _file: file,
                        path: lock_path.to_path_buf(),
                    }))
                }
                Err(e) if e.raw_os_error() == Some(32) || e.kind() == std::io::ErrorKind::PermissionDenied => {
                    Ok(None)
                }
                Err(e) => Err(format!("无法创建单实例锁 {}: {e}", lock_path.display())),
            }
        }
        #[cfg(not(windows))]
        {
            let mut file = OpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .open(lock_path)
                .map_err(|e| format!("无法创建单实例锁 {}: {e}", lock_path.display()))?;
            let _ = file.set_len(0);
            let _ = write!(file, "{}", std::process::id());
            Ok(Some(Self {
                _file: file,
                path: lock_path.to_path_buf(),
            }))
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Return current process working-set / RSS memory usage in MiB for the status bar.
pub fn current_process_memory_mb() -> Option<u64> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct ProcessMemoryCounters {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
        }
        #[link(name = "psapi")]
        extern "system" {
            fn GetProcessMemoryInfo(
                process: *mut core::ffi::c_void,
                ppsmem_counters: *mut ProcessMemoryCounters,
                cb: u32,
            ) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
        }
        let mut counters = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        let ok = unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters as *mut ProcessMemoryCounters,
                counters.cb,
            )
        };
        if ok != 0 {
            Some((counters.working_set_size as u64) / (1024 * 1024))
        } else {
            None
        }
    }
    #[cfg(target_os = "linux")]
    {
        let statm = fs::read_to_string("/proc/self/statm").ok()?;
        let rss_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        Some((rss_pages * 4096) / (1024 * 1024))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_lock_prevents_second_acquire_on_windows() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = tmp.path().join("app.lock");
        let guard = SingleInstanceGuard::try_acquire(&lock).unwrap();
        assert!(guard.is_some());
        #[cfg(windows)]
        {
            let second = SingleInstanceGuard::try_acquire(&lock).unwrap();
            assert!(second.is_none());
        }
        drop(guard);
        let third = SingleInstanceGuard::try_acquire(&lock).unwrap();
        assert!(third.is_some());
    }

    #[test]
    fn current_process_memory_returns_reasonable_value() {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let mb = current_process_memory_mb();
            assert!(mb.is_some());
            assert!(mb.unwrap() > 0);
        }
    }
}
