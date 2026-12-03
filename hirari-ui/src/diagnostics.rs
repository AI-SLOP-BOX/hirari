//! Crash reporting and file logging.
//!
//! A commercial DAW must survive inspection after it dies. Before this
//! module the release binary ran with `panic = "abort"` and no logger, so a
//! crash left no trace and every `log::warn!` in the UI was discarded. Both
//! paths now land in the platform log directory:
//!
//! - `hirari.log`: append-only session log (warnings and errors survive the
//!   process; the `log` facade's 24 UI call sites become real records)
//! - `crashes/hirari-crash-<epoch>.log`: one report per panic, written by a
//!   hook installed before any other startup work, then the default hook
//!   still runs so abort/stderr behavior is unchanged.

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Keeps the newest crash reports; older files beyond the cap are removed so
/// a long-running install cannot accumulate unbounded crash artifacts.
const MAX_CRASH_REPORTS: usize = 20;
const AUTOSAVE_PATH: &str = "hirari-autosave.hirari";
const CRASH_DIR_NAME: &str = "crashes";
const LOG_FILE_NAME: &str = "hirari.log";

struct FileLogger {
    file: Mutex<Option<File>>,
}

static LOGGER: OnceLock<FileLogger> = OnceLock::new();

/// Platform log directory: `~/Library/Logs/Hirari` on macOS, the XDG state
/// directory elsewhere. Tests and CI pin it with `HIRARI_LOG_DIR` so runs do
/// not touch the developer's real log directory.
pub fn log_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("HIRARI_LOG_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let home = std::env::var("HOME")
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
    #[cfg(target_os = "macos")]
    {
        PathBuf::from(home).join("Library/Logs/Hirari")
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Ok(xdg) = std::env::var("XDG_STATE_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("hirari");
            }
        }
        PathBuf::from(home).join(".local/state/hirari")
    }
}

fn log_file_path() -> PathBuf {
    log_dir().join(LOG_FILE_NAME)
}

/// UTC wall-clock string from a Unix epoch instant, formatted without a
/// dependency (the civil-from-days conversion is Howard Hinnant's algorithm).
pub fn format_utc_timestamp(epoch_seconds: u64) -> String {
    let days = epoch_seconds / 86_400;
    let seconds_of_day = epoch_seconds % 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds_of_day / 3_600,
        (seconds_of_day % 3_600) / 60,
        seconds_of_day % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

fn epoch_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Caps the session log at one rotated generation: a `hirari.log` larger
/// than 10 MiB is renamed to `hirari.log.1` (replacing the previous
/// generation) before the new session appends. Without this the log grows
/// unbounded across a long-lived install.
fn rotate_session_log() {
    let path = log_file_path();
    let Ok(metadata) = std::fs::metadata(&path) else {
        return;
    };
    if metadata.len() <= 10 * 1024 * 1024 {
        return;
    }
    let rotated = path.with_extension("log.1");
    let _ = std::fs::remove_file(&rotated);
    if std::fs::rename(&path, &rotated).is_ok() {
        // `log` is not installed yet, so this lands in the next session's
        // first lines only if called again; report through stderr for now.
        eprintln!("rotated {} to {}", path.display(), rotated.display());
    }
}

/// The most recent crash report, if any. Surfaced once at startup so a user
/// reporting a bug knows a report exists on disk.
pub fn latest_crash_report() -> Option<PathBuf> {
    latest_crash_report_in(&crash_dir())
}

fn latest_crash_report_in(dir: &std::path::Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    entries
        .flatten()
        .filter_map(|entry| entry.metadata().ok().map(|meta| (meta, entry.path())))
        .filter(|(meta, _)| meta.is_file())
        .max_by_key(|(meta, _)| meta.modified().ok())
        .map(|(_, path)| path)
}

fn open_log_file() -> Option<File> {
    std::fs::create_dir_all(log_dir()).ok()?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file_path())
        .ok()
}

/// Installs the file logger and the panic hook. Call once, before any other
/// startup work, so panics during initialization are also captured.
pub fn install() {
    rotate_session_log();
    let _ = LOGGER.set(FileLogger {
        file: Mutex::new(open_log_file()),
    });
    let _ = log::set_boxed_logger(Box::new(
        LOGGER.get().expect("logger just installed").clone_handle(),
    ));
    log::set_max_level(LevelFilter::Info);
    install_panic_hook();
    log::info!(
        "Hirari {} starting (profile={}, target={} {}, pid={})",
        env!("CARGO_PKG_VERSION"),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::process::id()
    );
}

impl FileLogger {
    fn clone_handle(&self) -> FileLogger {
        FileLogger {
            file: Mutex::new(open_log_file()),
        }
    }
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Info
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {:<5} {}: {}\n",
            format_utc_timestamp(epoch_seconds()),
            record.level().as_str(),
            record.module_path().unwrap_or("hirari"),
            record.args()
        );
        let mut guard = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(file) = guard.as_mut() else {
            return;
        };
        let _ = file.write_all(line.as_bytes());
    }

    fn flush(&self) {
        let mut guard = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(file) = guard.as_mut() {
            let _ = file.flush();
        }
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write_crash_report(info);
        previous(info);
    }));
}

fn crash_dir() -> PathBuf {
    log_dir().join(CRASH_DIR_NAME)
}

/// Crash report file name for an epoch instant. Exposed for tests.
pub fn crash_report_name(epoch_seconds: u64) -> String {
    format!("hirari-crash-{epoch_seconds}.log")
}

fn write_crash_report(info: &std::panic::PanicHookInfo<'_>) {
    let dir = crash_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return; // Even the crash path must not panic.
    }
    let path = dir.join(crash_report_name(epoch_seconds()));
    let thread = std::thread::current();
    let payload = info
        .payload()
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "<non-string panic payload>".to_owned());
    let report = format!(
        "Hirari crash report\n\
         version:    {}\n\
         profile:    {}\n\
         target:     {} {}\n\
         pid:        {}\n\
         thread:     {}\n\
         location:   {}:{}\n\
         time_utc:   {}\n\
         payload:    {}\n\
         \nbacktrace:\n{}\n",
        env!("CARGO_PKG_VERSION"),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::process::id(),
        thread.name().unwrap_or("<unnamed>"),
        info.location()
            .map(|location| location.file())
            .unwrap_or("<unknown>"),
        info.location().map(|location| location.line()).unwrap_or(0),
        format_utc_timestamp(epoch_seconds()),
        payload,
        std::backtrace::Backtrace::force_capture(),
    );
    // Unwinding write: report first, then prune.
    let _ = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .and_then(|mut file| file.write_all(report.as_bytes()));
    prune_crash_reports(&dir);
}

fn prune_crash_reports(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut reports: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|entry| {
            (
                entry.path(),
                entry.metadata().and_then(|meta| meta.modified()),
            )
        })
        .filter_map(|(path, modified)| modified.ok().map(|modified| (modified, path)))
        .collect();
    if reports.len() <= MAX_CRASH_REPORTS {
        return;
    }
    reports.sort();
    let excess = reports.len() - MAX_CRASH_REPORTS;
    for (_, path) in reports.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// Session autosave file kept beside the log directory. A fixed name means
/// there is exactly one known recovery location; `rotate_previous_autosave`
/// preserves the last crashed session's copy before a new session overwrites it.
pub fn autosave_path() -> PathBuf {
    log_dir().join(AUTOSAVE_PATH)
}

/// Moves an existing autosave file to a timestamped recovery file so the new
/// session's autosave cannot destroy the previous session's last state.
/// Returns the recovery path when a stale autosave existed.
pub fn rotate_previous_autosave() -> Option<PathBuf> {
    let previous = autosave_path();
    let metadata = std::fs::metadata(&previous).ok()?;
    let _ = metadata;
    let recovery = log_dir().join(format!("hirari-recovery-{}.hirari", epoch_seconds()));
    std::fs::rename(&previous, &recovery).ok()?;
    log::warn!(
        "previous session left an autosave; preserved at {}",
        recovery.display()
    );
    Some(recovery)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_render_as_utc_iso8601() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01T00:00:00Z");
        // 2026-11-28T00:00:00Z is 1_795_824_000 epoch seconds.
        assert_eq!(format_utc_timestamp(1_795_824_000), "2026-11-28T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_795_824_061), "2026-11-28T00:01:01Z");
        // Leap-year boundary: 2024-02-29.
        assert_eq!(format_utc_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn crash_report_names_carry_their_epoch() {
        assert_eq!(crash_report_name(1_234), "hirari-crash-1234.log");
    }

    /// Both tests below mutate the process-global `HIRARI_LOG_DIR`. `cargo
    /// test` runs a target's tests on parallel threads by default (CI's
    /// workspace run does), so they take this lock instead of assuming a
    /// single-threaded harness.
    static ENV_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn log_dir_honors_the_override() {
        let _guard = ENV_GUARD.lock().unwrap_or_else(|error| error.into_inner());
        let previous = std::env::var("HIRARI_LOG_DIR").ok();
        std::env::set_var("HIRARI_LOG_DIR", "/tmp/hirari-log-dir-test");
        assert_eq!(log_dir(), PathBuf::from("/tmp/hirari-log-dir-test"));
        match previous {
            Some(value) => std::env::set_var("HIRARI_LOG_DIR", value),
            None => std::env::remove_var("HIRARI_LOG_DIR"),
        }
    }

    #[test]
    fn crash_reports_keep_only_the_newest_cap() {
        let sandbox = std::env::temp_dir().join(format!(
            "hirari-crash-prune-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let dir = sandbox.join(CRASH_DIR_NAME);
        std::fs::create_dir_all(&dir).unwrap();
        let base = std::time::SystemTime::now();
        for index in 0..(MAX_CRASH_REPORTS + 5) {
            let stamp = base - std::time::Duration::from_secs((index + 1) as u64 * 10);
            let file = dir.join(crash_report_name(index as u64));
            std::fs::write(&file, b"report").unwrap();
            let stamp = stamp.into();
            let _ = std::fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(stamp);
        }
        prune_crash_reports(&dir);
        let remaining = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(remaining, MAX_CRASH_REPORTS, "older reports must be pruned");
        // Larger indices carry older stamps: the oldest must be pruned first.
        assert!(
            dir.join(crash_report_name(0)).exists(),
            "the newest report must survive"
        );
        assert!(
            !dir.join(crash_report_name(MAX_CRASH_REPORTS as u64 + 4))
                .exists(),
            "the oldest report must be removed first"
        );
        let _ = std::fs::remove_dir_all(&sandbox);
    }

    #[test]
    fn latest_crash_report_picks_the_newest_file() {
        let sandbox = std::env::temp_dir().join(format!(
            "hirari-crash-latest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        let dir = sandbox.join(CRASH_DIR_NAME);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(
            latest_crash_report_in(&dir).is_none(),
            "empty dir yields none"
        );
        let older = dir.join("hirari-crash-1.log");
        let newer = dir.join("hirari-crash-2.log");
        std::fs::write(&older, b"old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&newer, b"new").unwrap();
        assert_eq!(latest_crash_report_in(&dir), Some(newer.clone()));
        let _ = std::fs::remove_dir_all(&sandbox);
    }

    #[test]
    fn a_previous_autosave_is_rotated_not_destroyed() {
        let _guard = ENV_GUARD.lock().unwrap_or_else(|error| error.into_inner());
        let sandbox = std::env::temp_dir().join(format!(
            "hirari-rotate-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&sandbox).unwrap();
        // SAFETY: single-threaded test, restored immediately after the call.
        let previous = std::env::var("HIRARI_LOG_DIR").ok();
        std::env::set_var("HIRARI_LOG_DIR", &sandbox);
        let autosave = sandbox.join(AUTOSAVE_PATH);
        std::fs::write(&autosave, b"stale project").unwrap();
        let recovered = rotate_previous_autosave();
        assert!(recovered.is_some(), "a stale autosave must be preserved");
        assert!(!autosave.exists(), "the fixed autosave slot must be free");
        let recovered = recovered.unwrap();
        assert_eq!(std::fs::read(&recovered).unwrap(), b"stale project");
        assert!(recovered.starts_with(&sandbox));
        // A second call with no autosave present reports none.
        assert!(rotate_previous_autosave().is_none());
        let _ = std::fs::remove_dir_all(&sandbox);
        match previous {
            Some(value) => std::env::set_var("HIRARI_LOG_DIR", value),
            None => std::env::remove_var("HIRARI_LOG_DIR"),
        }
    }
}
