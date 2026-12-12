//! Plugin-local state of the log viewer panel.

use std::sync::{Mutex, OnceLock};

/// How many log lines the buffer keeps. Old lines are dropped from the front.
pub const MAX_LINES: usize = 5000;

pub struct State {
    /// Raw log lines, oldest first.
    pub lines: Vec<String>,
    /// Case-insensitive text filter.
    pub filter: String,
    /// Show DEBUG / TRACE lines.
    pub show_debug: bool,
    /// Transient status text (e.g. where the log was exported).
    pub status: String,
    /// Path of the raw log file, for "Open file".
    pub log_path: String,
}

impl State {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            filter: String::new(),
            show_debug: true,
            status: String::new(),
            log_path: default_log_path(),
        }
    }
}

/// `<exe dir>/logs/kroner-host.log` - the host writes its log next to its own
/// executable, and the plugin runner runs from the same directory.
fn default_log_path() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("logs").join("kroner-host.log")))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "logs/kroner-host.log".to_string())
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

/// Runs `f` with the plugin state. Lock poisoning is not expected (no panic
/// while holding it), so a poisoned lock falls back to a fresh state.
pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mutex = STATE.get_or_init(|| Mutex::new(State::new()));
    let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}

/// Pushes one line into the buffer, capping its length.
pub fn push_line(line: String) {
    with(|s| {
        s.lines.push(line);
        if s.lines.len() > MAX_LINES {
            let excess = s.lines.len() - MAX_LINES;
            s.lines.drain(0..excess);
        }
    });
}
