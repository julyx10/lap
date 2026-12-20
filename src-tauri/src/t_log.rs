use chrono::Utc;
use std::{
    backtrace::Backtrace,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB per log file
const MAX_ARCHIVES: usize = 3;
const MAX_FRONTEND_MESSAGE_CHARS: usize = 1024;
const MAX_FRONTEND_STACK_CHARS: usize = 4096;
const FRONTEND_DEDUP_WINDOW: Duration = Duration::from_secs(1);
const LOG_QUEUE_CAPACITY: usize = 512;
const LOG_FLUSH_TIMEOUT: Duration = Duration::from_millis(100);

static VERBOSE: AtomicBool = AtomicBool::new(false);
static LOGGER: OnceLock<Option<Mutex<FileLogger>>> = OnceLock::new();
static LOG_QUEUE: OnceLock<mpsc::SyncSender<LogMessage>> = OnceLock::new();
static LAST_FRONTEND_ERROR: OnceLock<Mutex<Option<(String, Instant)>>> = OnceLock::new();

enum LogMessage {
    Line(String),
    Flush(mpsc::Sender<()>),
}

struct FileLogger {
    path: PathBuf,
    max_bytes: u64,
    max_archives: usize,
    file: Option<File>,
    written: u64,
}

impl FileLogger {
    fn open(path: PathBuf, max_bytes: u64, max_archives: usize) -> Self {
        let mut logger = Self {
            path,
            max_bytes,
            max_archives,
            file: None,
            written: 0,
        };
        logger.reopen();
        logger
    }

    fn reopen(&mut self) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let existing_len = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if existing_len >= self.max_bytes {
            self.rotate();
        }
        match OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            Ok(file) => {
                self.written = file.metadata().map(|m| m.len()).unwrap_or(0);
                self.file = Some(file);
            }
            Err(err) => {
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "Failed to open log file {:?}: {}",
                    self.path,
                    err
                );
                self.file = None;
                self.written = 0;
            }
        }
    }

    fn rotate(&mut self) {
        self.file = None;
        if self.max_archives == 0 {
            let _ = fs::remove_file(&self.path);
            self.written = 0;
            return;
        }
        for idx in (1..=self.max_archives).rev() {
            let target = archive_path(&self.path, idx);
            if idx == self.max_archives {
                let _ = fs::remove_file(&target);
            }
            let src = if idx == 1 {
                self.path.clone()
            } else {
                archive_path(&self.path, idx - 1)
            };
            if src.exists() {
                let _ = fs::rename(&src, &target);
            }
        }
        self.written = 0;
    }

    fn write_line(&mut self, line: &str) {
        let bytes_needed = line.len() as u64 + 1;
        if self.file.is_none() || self.written.saturating_add(bytes_needed) > self.max_bytes {
            if self.written > 0 && self.written.saturating_add(bytes_needed) > self.max_bytes {
                self.rotate();
            }
            self.reopen();
        }
        if let Some(file) = self.file.as_mut() {
            if writeln!(file, "{line}").is_ok() {
                let _ = file.flush();
                self.written = self.written.saturating_add(bytes_needed);
            }
        }
    }
}

fn archive_path(base: &Path, index: usize) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(format!(".{index}"));
    PathBuf::from(os)
}

fn detect_verbose() -> bool {
    let env_verbose = std::env::var("LAP_LOG")
        .ok()
        .map(|val| {
            let v = val.trim().to_ascii_lowercase();
            matches!(v.as_str(), "debug" | "trace" | "verbose" | "1" | "true")
        })
        .unwrap_or(false);
    let arg_verbose = std::env::args_os().any(|arg| arg == "--verbose" || arg == "-v");
    env_verbose || arg_verbose
}

pub fn log_file_path() -> Result<PathBuf, String> {
    Ok(crate::t_config::get_app_data_dir()?
        .join("logs")
        .join("lap.log"))
}

pub fn init() {
    let verbose = detect_verbose();
    VERBOSE.store(verbose, Ordering::Relaxed);
    #[cfg(target_os = "windows")]
    if verbose {
        attach_parent_console();
    }

    let (sender, receiver) = mpsc::sync_channel(LOG_QUEUE_CAPACITY);
    if std::thread::Builder::new()
        .name("lap-log".into())
        .spawn(move || {
            for message in receiver {
                match message {
                    LogMessage::Line(line) => write_line(&line),
                    LogMessage::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        })
        .is_ok()
    {
        let _ = LOG_QUEUE.set(sender);
    }

    info(
        "app",
        &format!(
            "=== Lap v{} ({}/{}, verbose={}) started ===",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            verbose
        ),
    );

    std::panic::set_hook(Box::new(|panic_info| {
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("unnamed");
        let backtrace = Backtrace::force_capture();
        let message = format!(
            "Unhandled panic on thread '{thread_name}': {panic_info}\nBacktrace:\n{backtrace}"
        );
        // Panics can abort the process before the ordinary queue is drained.
        flush_pending();
        write_line(&format_entry("PANIC", "panic", &message));
    }));
}

#[cfg(target_os = "windows")]
fn attach_parent_console() {
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE,
    };
    unsafe {
        // Preserve inherited output (including redirected stderr). Explorer
        // launches have no parent console, in which case attachment simply fails.
        if !GetStdHandle(STD_ERROR_HANDLE).is_ok_and(|handle| !handle.is_invalid()) {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn format_entry(level: &str, target: &str, message: &str) -> String {
    let ts = Utc::now().format("%Y-%m-%d %H:%M:%S%.3fZ");
    format!("{ts} [{level}] [{target}] {message}")
}

fn write_line(line: &str) {
    if let Some(logger) = LOGGER.get_or_init(|| {
        log_file_path()
            .ok()
            .map(|path| Mutex::new(FileLogger::open(path, MAX_LOG_BYTES, MAX_ARCHIVES)))
    }) {
        let mut guard = logger
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.write_line(line);
    }
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

fn write_entry(level: &str, target: &str, message: &str) {
    let line = format_entry(level, target, message);
    if let Some(queue) = LOG_QUEUE.get() {
        if let Err(mpsc::TrySendError::Disconnected(LogMessage::Line(line))) =
            queue.try_send(LogMessage::Line(line))
        {
            write_line(&line);
        }
    } else {
        write_line(&line);
    }
}

pub fn flush_pending() {
    if let Some(queue) = LOG_QUEUE.get() {
        let (done, completed) = mpsc::channel();
        if queue.try_send(LogMessage::Flush(done)).is_ok() {
            let _ = completed.recv_timeout(LOG_FLUSH_TIMEOUT);
        }
    }
}

pub fn info(target: &str, message: &str) {
    write_entry("INFO", target, message);
}

#[allow(dead_code)]
pub fn warn(target: &str, message: &str) {
    write_entry("WARN", target, message);
}

pub fn error(target: &str, message: &str) {
    write_entry("ERROR", target, message);
}

pub fn is_verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

pub fn debug(target: &str, message: &str) {
    if is_verbose() {
        write_entry("DEBUG", target, message);
    }
}

pub fn trace_invokes(
    handler: impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
    move |invoke| {
        debug("ipc", invoke.message.command());
        handler(invoke)
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("…");
            break;
        }
        out.push(ch);
    }
    out
}

#[tauri::command]
pub fn log_frontend_error(window: String, source: String, message: String, stack: Option<String>) {
    let window = truncate_chars(window.trim(), 64);
    let source = truncate_chars(source.trim(), 64);
    let message = truncate_chars(message.trim(), MAX_FRONTEND_MESSAGE_CHARS);
    if message.is_empty() {
        return;
    }

    let dedup_key = format!("{window}:{source}:{message}");
    let now = Instant::now();
    let tracker = LAST_FRONTEND_ERROR.get_or_init(|| Mutex::new(None));
    if let Ok(mut last) = tracker.lock() {
        if let Some((prev_key, prev_time)) = last.as_ref() {
            if prev_key == &dedup_key && now.duration_since(*prev_time) < FRONTEND_DEDUP_WINDOW {
                return;
            }
        }
        *last = Some((dedup_key, now));
    }

    let target = format!("frontend:{window}:{source}");
    match stack
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, MAX_FRONTEND_STACK_CHARS))
    {
        Some(stack) => error(&target, &format!("{message}\n{stack}")),
        None => error(&target, &message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_entries_and_rotates_archives() {
        let dir = std::env::temp_dir().join(format!("lap-log-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lap.log");

        let mut logger = FileLogger::open(path.clone(), 120, 2);
        logger.write_line("first line of moderate length for rotation test 00001");
        logger.write_line("second line of moderate length for rotation test 0002");
        logger.write_line("third line triggers rotation into archive .1 now 0003");
        logger.write_line("fourth line fills current log again before next 0004");
        logger.write_line("fifth line triggers second rotation into archive .2!");

        assert!(path.exists());
        assert!(archive_path(&path, 1).exists());
        assert!(archive_path(&path, 2).exists());
        assert!(!archive_path(&path, 3).exists());

        let current = fs::read_to_string(&path).unwrap();
        assert!(current.contains("fifth line"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncates_utf8_safely() {
        assert_eq!(truncate_chars("hello", 10), "hello");
        assert_eq!(truncate_chars("你好世界测试", 4), "你好世界…");
    }

    #[test]
    fn initialized_logger_records_frontend_errors_and_panics() {
        const CHILD_DIR: &str = "LAP_LOG_TEST_CHILD_DIR";
        if let Some(dir) = std::env::var_os(CHILD_DIR) {
            let profile = PathBuf::from(dir).join("profile");
            crate::t_config::set_app_identifier(profile.to_str().unwrap());
            init();
            debug("ipc", "example_command");
            log_frontend_error(
                "main".into(),
                "vue".into(),
                "test frontend error".into(),
                None,
            );
            panic!("test panic");
        }

        let dir = std::env::temp_dir().join(format!("lap-log-panic-test-{}", uuid::Uuid::new_v4()));
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "t_log::tests::initialized_logger_records_frontend_errors_and_panics",
            ])
            .env(CHILD_DIR, &dir)
            .env("LAP_LOG", "debug")
            .output()
            .unwrap();
        assert!(!output.status.success());
        let profile = if cfg!(debug_assertions) {
            "profile.debug"
        } else {
            "profile"
        };
        let log = fs::read_to_string(dir.join(profile).join("logs/lap.log")).unwrap();
        assert!(log.contains("[DEBUG] [ipc] example_command"));
        assert!(log.contains("[ERROR] [frontend:main:vue] test frontend error"));
        assert!(log.contains("[PANIC] [panic]"));
        assert!(log.contains("test panic"));
        assert!(log.contains("Backtrace:"));
        let _ = fs::remove_dir_all(dir);
    }
}
