//! Plugin-local state of the process explorer panel.

use kroner_plugin_api::serde_json::Value;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct Row {
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub cpu: f32,
    #[serde(default)]
    pub mem_kb: u64,
    #[serde(default)]
    pub status: String,
    /// `kill`, `unload` or empty (the host kernel itself).
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub plugin_path: Option<String>,
    /// Optional structured metadata from `register_process_meta`.
    #[serde(default)]
    pub label: Option<String>,
    /// Optional grouping key from `register_process_meta`.
    #[serde(default)]
    pub group: Option<String>,
}

pub struct State {
    /// Last received snapshot (empty until the kernel publishes one).
    pub rows: Vec<Row>,
    /// Case-insensitive filter on name and parent.
    pub filter: String,
}

impl State {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            filter: String::new(),
        }
    }
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mutex = STATE.get_or_init(|| Mutex::new(State::new()));
    let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}

/// Replaces the process list from a `process.snapshot` payload.
pub fn apply_snapshot(payload: &[u8]) {
    let Ok(value) = serde_json::from_slice::<Value>(payload) else { return };
    let Some(rows) = value.get("processes").cloned() else { return };
    let Ok(rows) = serde_json::from_value::<Vec<Row>>(rows) else { return };
    with(|s| s.rows = rows);
}
