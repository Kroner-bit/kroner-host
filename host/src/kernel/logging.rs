use crossbeam_channel::{unbounded, Receiver, Sender};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::fmt::MakeWriter;

/// True while a log line is being published on the bus (`log.line`). The
/// logging bridge suppresses feeding the channel during that window, so the
/// bus's own log lines (e.g. "Bus: publish") never feed back into the feed.
static BUS_FEED_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Host-internal: see [`BUS_FEED_ACTIVE`].
pub fn set_bus_feed_active(active: bool) {
    BUS_FEED_ACTIVE.store(active, Ordering::SeqCst);
}

fn bus_feed_active() -> bool {
    BUS_FEED_ACTIVE.load(Ordering::SeqCst)
}

/// Bridges each formatted log chunk to three sinks at once:
/// 1. stdout (visible when launched from a terminal),
/// 2. the log file on disk,
/// 3. a channel the kernel forwards to the `log.line` bus topic, from where
///    the log viewer plugin feeds the Logs panel.
///
/// Both stdout and the file go through `tracing_appender`'s non-blocking
/// workers. This is critical on Windows: when the console window has an
/// active QuickEdit text selection, direct console writes BLOCK the calling
/// thread indefinitely - which froze the whole UI whenever a log line was
/// written while the user had (even accidentally) selected text in the cmd
/// window. Routing every sink through async workers makes the UI immune.
#[derive(Clone)]
pub struct LogBridge {
    file: NonBlocking,
    stdout: NonBlocking,
    tx: Sender<String>,
}

impl Write for LogBridge {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // Neither sink can block the calling thread.
        let _ = self.stdout.write_all(buf);
        let _ = self.file.write_all(buf);
        if !bus_feed_active() {
            let _ = self.tx.send(String::from_utf8_lossy(buf).into_owned());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        // The non_blocking workers flush on their own schedule.
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogBridge {
    type Writer = LogBridge;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Result of logging initialisation. The guards must be kept alive for the
/// program's lifetime so pending writes are flushed on exit.
pub struct Logging {
    pub ui_rx: Receiver<String>,
    pub log_path: PathBuf,
    pub _guards: Vec<WorkerGuard>,
}

/// Windows-only best effort: disable QuickEdit mode on the parent console so
/// accidental mouse selections in the cmd window can no longer pause stdout
/// writes (and with them, the entire application).
#[cfg(windows)]
fn disable_console_quick_edit() -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, SetConsoleMode, CONSOLE_MODE, ENABLE_EXTENDED_FLAGS, ENABLE_QUICK_EDIT_MODE,
    };
    unsafe {
        let h: HANDLE = std::io::stdin().as_raw_handle() as _;
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut mode: CONSOLE_MODE = 0;
        if GetConsoleMode(h, &mut mode) == 0 {
            return false; // no console attached (e.g. launched by double-click)
        }
        // To change QuickEdit you must also set ENABLE_EXTENDED_FLAGS.
        let new_mode = (mode & !ENABLE_QUICK_EDIT_MODE) | ENABLE_EXTENDED_FLAGS;
        SetConsoleMode(h, new_mode) != 0
    }
}

#[cfg(not(windows))]
fn disable_console_quick_edit() -> bool {
    false
}

/// Initialises the global `tracing` subscriber.
///
/// Verbosity is controlled by the `RUST_LOG` environment variable
/// (e.g. `RUST_LOG=debug`, `RUST_LOG=info,wry=warn`).
/// The default is `info` for external crates and `debug` for the host itself.
pub fn init_logging() -> Logging {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let log_dir = exe_dir.join("logs");
    let _ = std::fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("kroner-host.log");

    let (tx, ui_rx) = unbounded::<String>();

    // File sink (non-blocking worker).
    let appender = tracing_appender::rolling::never(&log_dir, "kroner-host.log");
    let (file, file_guard) = tracing_appender::non_blocking(appender);

    // Stdout sink (separate non-blocking worker) - the UI thread must never
    // write to the console directly, or a paused/selected console window
    // freezes the whole app.
    let (stdout, stdout_guard) = tracing_appender::non_blocking(io::stdout());

    let quick_edit = disable_console_quick_edit();

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,host=debug"));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(LogBridge { file, stdout, tx })
        .with_ansi(false)
        .with_target(true)
        .try_init();

    tracing::info!(quick_edit_disabled = quick_edit, "Console QuickEdit mode disabled (best effort)");

    Logging {
        ui_rx,
        log_path,
        _guards: vec![file_guard, stdout_guard],
    }
}
