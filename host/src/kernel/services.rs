//! Host services for plugins.
//!
//! Since the built-in panels (Logs, Process Monitor, Message Bus, Plugin
//! Manager, Bus Graph) moved out into plugins, the kernel no longer renders
//! them - it *serves* them. This module publishes point-in-time snapshots of
//! the host's state on the bus and serves the request topics plugins send:
//!
//! | Topic               | Direction | Payload |
//! |---------------------|-----------|---------|
//! | `log.line`          | host -> plugins | plain UTF-8 log line |
//! | `process.snapshot`  | host -> plugins | JSON [`ProcessSnapshot`] |
//! | `plugin.registry`   | host -> plugins | JSON [`PluginRegistry`] |
//! | `bus.snapshot`      | host -> plugins | JSON [`BusSnapshotMsg`] |
//! | `host.status`       | host -> plugins | JSON string (status text) |
//! | `process.kill`      | plugin -> host | `{"pid": u32}` |
//! | `plugin.load`       | plugin -> host | `{"path": "..."}` |
//! | `plugin.unload`     | plugin -> host | `{"path": "..."}` |
//! | `plugin.reload`     | plugin -> host | `{"path": "..."}` (hot reload) |
//! | `plugin.autoreload` | plugin -> host | `{"enabled": bool}` |
//! | `plugin.refresh`    | plugin -> host | `{}` |
//!
//! Snapshots are published at most once per second and only while a plugin
//! actually subscribes to them, so an idle host does not generate traffic.

use super::bus::{BusEvent, MessageBus, WILDCARD_TOPIC};
use super::plugin_host::{available_plugins, plugin_dir, entry_for, PluginEntry, PluginManager};
use super::process::ProcessRegistry;
use crossbeam_channel::Receiver;
use serde::Serialize;
use std::time::{Duration, Instant};

/// Bus topic carrying one formatted log line per message (plain UTF-8).
pub const LOG_LINE_TOPIC: &str = "log.line";
/// Bus topic carrying periodic [`ProcessSnapshot`] JSON.
pub const PROCESS_SNAPSHOT_TOPIC: &str = "process.snapshot";
/// Request topic: `{"pid": u32}` - the host kills that process.
pub const PROCESS_KILL_TOPIC: &str = "process.kill";
/// Bus topic carrying periodic [`PluginRegistry`] JSON.
pub const PLUGIN_REGISTRY_TOPIC: &str = "plugin.registry";
/// Request topic: `{"path": "..."}` - the host starts that plugin.
pub const PLUGIN_LOAD_TOPIC: &str = "plugin.load";
/// Request topic: `{"path": "..."}` - the host unloads that plugin.
pub const PLUGIN_UNLOAD_TOPIC: &str = "plugin.unload";
/// Request topic: `{"path": "..."}` - the host hot-reloads that plugin.
pub const PLUGIN_RELOAD_TOPIC: &str = "plugin.reload";
/// Request topic: `{"enabled": bool}` - switches auto reload on/off.
pub const PLUGIN_AUTORELOAD_TOPIC: &str = "plugin.autoreload";
/// Request topic: `{}` - the host rescans the plugin folder.
pub const PLUGIN_REFRESH_TOPIC: &str = "plugin.refresh";
/// Bus topic carrying periodic [`BusSnapshotMsg`] JSON.
pub const BUS_SNAPSHOT_TOPIC: &str = "bus.snapshot";
/// Bus topic carrying the host status text (JSON string).
pub const HOST_STATUS_TOPIC: &str = "host.status";

/// Owner id the kernel uses for its own bus subscriptions.
const SERVICE_OWNER: &str = "HostKernel";

/// How often the periodic snapshots are published.
const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------------------
// Snapshot payload types (serde == the wire format)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ProcessSnapshot {
    pub host_pid: u32,
    pub processes: Vec<ProcessRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProcessRow {
    pub pid: u32,
    pub name: String,
    pub parent: String,
    pub cpu: f32,
    pub mem_kb: u64,
    pub status: String,
    /// `kill`, `unload` or empty (the host kernel itself).
    pub action: String,
    /// Plugin path for `unload` rows.
    pub plugin_path: Option<String>,
    /// Optional structured metadata from `register_process_meta`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Optional grouping key from `register_process_meta`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginRegistry {
    pub folder: String,
    pub available: Vec<PluginEntryView>,
    pub loaded: Vec<LoadedView>,
    pub autostart: Vec<String>,
    /// Whether automatic hot reload is enabled (Phase 5).
    pub auto_reload: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginEntryView {
    pub name: String,
    pub path: String,
    pub is_python: bool,
    pub loaded: bool,
    pub pending: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoadedView {
    pub name: String,
    pub path: String,
    pub is_python: bool,
    pub pid: Option<u32>,
    pub topics: Vec<String>,
    /// True while a hot reload build/reload cycle runs for this plugin.
    pub reloading: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BusSnapshotMsg {
    pub edges: Vec<EdgeMsg>,
    /// (subscriber, topic) pairs.
    pub subscriptions: Vec<(String, String)>,
    /// (topic, subscriber count) of every known topic.
    pub topics: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EdgeMsg {
    pub sender: String,
    pub topic: String,
    pub messages: u64,
    pub bytes: u64,
    pub msgs_per_sec: f64,
    pub bytes_per_sec: f64,
}

// ---------------------------------------------------------------------------
// ServiceHub
// ---------------------------------------------------------------------------

/// Runs the host's plugin-facing services every UI frame. Owns nothing the
/// kernel does not already own: it holds clones of the shared bus/registry
/// handles plus the log channel and the request subscriptions.
pub struct ServiceHub {
    bus: MessageBus,
    processes: ProcessRegistry,
    log_rx: Receiver<String>,
    requests: Receiver<BusEvent>,
    last_process: Instant,
    last_registry: Instant,
    last_bus: Instant,
    last_status: String,
}

impl ServiceHub {
    /// Creates the hub and subscribes to the plugin request topics.
    pub fn new(bus: MessageBus, processes: ProcessRegistry, log_rx: Receiver<String>) -> Self {
        let (req_tx, req_rx) = crossbeam_channel::unbounded();
        for topic in [
            PROCESS_KILL_TOPIC,
            PLUGIN_LOAD_TOPIC,
            PLUGIN_UNLOAD_TOPIC,
            PLUGIN_RELOAD_TOPIC,
            PLUGIN_AUTORELOAD_TOPIC,
            PLUGIN_REFRESH_TOPIC,
        ] {
            bus.subscribe(SERVICE_OWNER.to_string(), topic.to_string(), req_tx.clone());
        }
        Self {
            bus,
            processes,
            log_rx,
            requests: req_rx,
            last_process: Instant::now() - SNAPSHOT_INTERVAL,
            last_registry: Instant::now() - SNAPSHOT_INTERVAL,
            last_bus: Instant::now() - SNAPSHOT_INTERVAL,
            last_status: String::new(),
        }
    }

    /// Runs one service tick: forwards log lines, publishes due snapshots and
    /// serves plugin requests. `status` is the host's current status text.
    pub fn run(
        &mut self,
        plugin_manager: &mut PluginManager,
        available: &mut Vec<PluginEntry>,
        status: &str,
    ) {
        self.forward_log_lines();

        let now = Instant::now();
        if now.duration_since(self.last_process) >= SNAPSHOT_INTERVAL
            && self.bus.has_subscribers(PROCESS_SNAPSHOT_TOPIC)
        {
            self.last_process = now;
            self.publish_process_snapshot(plugin_manager);
        }
        if now.duration_since(self.last_registry) >= SNAPSHOT_INTERVAL
            && self.bus.has_subscribers(PLUGIN_REGISTRY_TOPIC)
        {
            self.last_registry = now;
            self.publish_plugin_registry(plugin_manager, available);
        }
        if now.duration_since(self.last_bus) >= SNAPSHOT_INTERVAL
            && self.bus.has_subscribers(BUS_SNAPSHOT_TOPIC)
        {
            self.last_bus = now;
            self.publish_bus_snapshot();
        }
        if status != self.last_status && self.bus.has_subscribers(HOST_STATUS_TOPIC) {
            self.last_status = status.to_string();
            self.publish_status(status);
        }

        self.serve_requests(plugin_manager, available);
    }

    /// Drains the log channel and publishes each line as `log.line`. While a
    /// line is being published the logging bridge suppresses feeding, so the
    /// bus's own "publish" debug lines never feed back into the channel.
    fn forward_log_lines(&mut self) {
        let feed = self.bus.has_subscribers(LOG_LINE_TOPIC) || self.bus.has_subscribers(WILDCARD_TOPIC);
        while let Ok(line) = self.log_rx.try_recv() {
            if !feed {
                continue;
            }
            let line = line.trim_end().to_string();
            super::logging::set_bus_feed_active(true);
            self.bus
                .publish(SERVICE_OWNER.to_string(), LOG_LINE_TOPIC.to_string(), line.into_bytes());
            super::logging::set_bus_feed_active(false);
        }
    }

    fn publish_process_snapshot(&self, plugin_manager: &PluginManager) {
        let host_pid = std::process::id();
        let plugin_paths: std::collections::HashMap<u32, String> = plugin_manager
            .loaded
            .iter()
            .filter_map(|p| p.pid.map(|pid| (pid, p.path.to_string_lossy().into_owned())))
            .collect();
        let rows = self
            .processes
            .list()
            .into_iter()
            .map(|p| {
                let (action, plugin_path) = if p.pid == host_pid {
                    (String::new(), None)
                } else if let Some(path) = plugin_paths.get(&p.pid) {
                    ("unload".to_string(), Some(path.clone()))
                } else {
                    ("kill".to_string(), None)
                };
                ProcessRow {
                    pid: p.pid,
                    name: p.name,
                    parent: p.parent_plugin,
                    cpu: p.cpu_usage,
                    mem_kb: p.memory_kb,
                    status: p.status,
                    action,
                    plugin_path,
                    label: p.label,
                    group: p.group,
                }
            })
            .collect();
        let snapshot = ProcessSnapshot { host_pid, processes: rows };
        publish(&self.bus, PROCESS_SNAPSHOT_TOPIC, &snapshot);
    }

    fn publish_plugin_registry(&self, plugin_manager: &PluginManager, available: &[PluginEntry]) {
        let registry = PluginRegistry {
            folder: plugin_dir().to_string_lossy().into_owned(),
            available: available
                .iter()
                .map(|e| PluginEntryView {
                    name: e.name.clone(),
                    path: e.path.to_string_lossy().into_owned(),
                    is_python: e.is_python,
                    loaded: plugin_manager.is_loaded(&e.path),
                    pending: plugin_manager.is_pending(&e.path),
                })
                .collect(),
            loaded: plugin_manager
                .loaded
                .iter()
                .map(|p| LoadedView {
                    name: p.name.clone(),
                    path: p.path.to_string_lossy().into_owned(),
                    is_python: p.is_python,
                    pid: p.pid,
                    topics: p.topics.lock().map(|t| t.clone()).unwrap_or_default(),
                    reloading: plugin_manager.is_reloading(&p.path),
                })
                .collect(),
            autostart: plugin_manager
                .autostart_paths()
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            auto_reload: plugin_manager.auto_reload(),
        };
        publish(&self.bus, PLUGIN_REGISTRY_TOPIC, &registry);
    }

    fn publish_bus_snapshot(&self) {
        let snap = self.bus.snapshot();
        let msg = BusSnapshotMsg {
            edges: snap
                .edges
                .into_iter()
                .map(|e| EdgeMsg {
                    sender: e.sender,
                    topic: e.topic,
                    messages: e.messages,
                    bytes: e.bytes,
                    msgs_per_sec: e.msgs_per_sec,
                    bytes_per_sec: e.bytes_per_sec,
                })
                .collect(),
            subscriptions: snap.subscriptions,
            topics: self.bus.known_topics(),
        };
        publish(&self.bus, BUS_SNAPSHOT_TOPIC, &msg);
    }

    fn publish_status(&self, status: &str) {
        self.bus.publish(
            SERVICE_OWNER.to_string(),
            HOST_STATUS_TOPIC.to_string(),
            serde_json::to_vec(status).unwrap_or_default(),
        );
    }

    /// Serves the request topics plugins publish.
    fn serve_requests(&mut self, plugin_manager: &mut PluginManager, available: &mut Vec<PluginEntry>) {
        while let Ok(ev) = self.requests.try_recv() {
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&ev.payload) else {
                tracing::warn!(sender = %ev.sender, topic = %ev.topic, "Service request: undecodable payload");
                continue;
            };
            match ev.topic.as_str() {
                PROCESS_KILL_TOPIC => {
                    if let Some(pid) = value.get("pid").and_then(|v| v.as_u64()) {
                        tracing::info!(pid = pid as u32, requested_by = %ev.sender, "Service: process kill request");
                        self.processes.kill_process(pid as u32);
                    }
                }
                PLUGIN_LOAD_TOPIC => {
                    if let Some(path) = value.get("path").and_then(|v| v.as_str()) {
                        tracing::info!(path = %path, requested_by = %ev.sender, "Service: plugin load request");
                        if let Some(entry) = entry_for(std::path::PathBuf::from(path)) {
                            if let Err(e) = plugin_manager.load(&entry) {
                                tracing::error!(plugin = %entry.name, error = %e, "Service: plugin load failed");
                            }
                        } else {
                            tracing::warn!(path = %path, "Service: plugin load request for a non-plugin file");
                        }
                    }
                }
                PLUGIN_UNLOAD_TOPIC => {
                    if let Some(path) = value.get("path").and_then(|v| v.as_str()) {
                        tracing::info!(path = %path, requested_by = %ev.sender, "Service: plugin unload request");
                        if let Err(e) = plugin_manager.unload_plugin(std::path::Path::new(path)) {
                            tracing::error!(path = %path, error = %e, "Service: plugin unload failed");
                        }
                    }
                }
                PLUGIN_RELOAD_TOPIC => {
                    if let Some(path) = value.get("path").and_then(|v| v.as_str()) {
                        tracing::info!(path = %path, requested_by = %ev.sender, "Service: plugin reload request");
                        if let Err(e) = plugin_manager.request_reload(std::path::Path::new(path)) {
                            tracing::error!(path = %path, error = %e, "Service: plugin reload failed");
                        }
                    }
                }
                PLUGIN_AUTORELOAD_TOPIC => {
                    if let Some(enabled) = value.get("enabled").and_then(|v| v.as_bool()) {
                        tracing::info!(enabled, requested_by = %ev.sender, "Service: auto reload toggle");
                        plugin_manager.set_auto_reload(enabled);
                    }
                }
                PLUGIN_REFRESH_TOPIC => {
                    tracing::info!(requested_by = %ev.sender, "Service: plugin folder refresh");
                    *available = available_plugins();
                }
                _ => {}
            }
        }
    }
}

/// Serialises `payload` and publishes it, logging failures once.
fn publish<T: Serialize>(bus: &MessageBus, topic: &str, payload: &T) {
    match serde_json::to_vec(payload) {
        Ok(bytes) => bus.publish(SERVICE_OWNER.to_string(), topic.to_string(), bytes),
        Err(e) => tracing::error!(topic = %topic, error = %e, "Service: could not serialise snapshot"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::bus::HOST_SENDER;

    #[test]
    fn snapshot_payloads_serialise_with_the_documented_fields() {
        // The plugins parse these payloads by field name - keep them stable.
        let process = serde_json::to_value(ProcessRow {
            pid: 1,
            name: "n".into(),
            parent: "p".into(),
            cpu: 1.0,
            mem_kb: 2,
            status: "Running".into(),
            action: "kill".into(),
            plugin_path: None,
            label: Some("run 42".into()),
            group: Some("run-42".into()),
        })
        .unwrap();
        for field in ["pid", "name", "parent", "cpu", "mem_kb", "status", "action"] {
            assert!(process.get(field).is_some(), "missing {field}");
        }
        // Metadata fields are present when set and omitted when not (the
        // plugins parse by field name with defaults).
        assert_eq!(process.get("label").unwrap(), "run 42");
        let bare = serde_json::to_value(ProcessRow {
            pid: 1,
            name: "n".into(),
            parent: "p".into(),
            cpu: 1.0,
            mem_kb: 2,
            status: "Running".into(),
            action: "kill".into(),
            plugin_path: None,
            label: None,
            group: None,
        })
        .unwrap();
        assert!(bare.get("label").is_none() && bare.get("group").is_none());

        let registry = serde_json::to_value(PluginRegistry {
            folder: "plugins".into(),
            available: Vec::new(),
            loaded: Vec::new(),
            autostart: Vec::new(),
            auto_reload: true,
        })
        .unwrap();
        for field in ["folder", "available", "loaded", "autostart", "auto_reload"] {
            assert!(registry.get(field).is_some(), "missing {field}");
        }

        let bus = serde_json::to_value(BusSnapshotMsg {
            edges: vec![EdgeMsg {
                sender: "a".into(),
                topic: "t".into(),
                messages: 1,
                bytes: 2,
                msgs_per_sec: 1.0,
                bytes_per_sec: 2.0,
            }],
            subscriptions: Vec::new(),
            topics: Vec::new(),
        })
        .unwrap();
        assert!(bus.get("edges").is_some());
        assert!(bus.get("subscriptions").is_some());
        assert!(bus.get("topics").is_some());
    }

    #[test]
    fn hub_serves_kill_request_from_the_bus() {
        let bus = MessageBus::new();
        let (log_tx, log_rx) = crossbeam_channel::unbounded();
        drop(log_tx);
        let mut hub = ServiceHub::new(bus.clone(), ProcessRegistry::new(), log_rx);
        let mut manager = PluginManager::new(bus.clone(), hub.processes.clone(), {
            let (tx, _rx) = crossbeam_channel::unbounded();
            tx
        });
        let mut available = Vec::new();

        // The hub subscribes with its own owner, so a publish reaches it.
        bus.publish(
            HOST_SENDER.to_string(),
            PROCESS_KILL_TOPIC.to_string(),
            br#"{"pid": 4242}"#.to_vec(),
        );
        hub.run(&mut manager, &mut available, "");
        // Killing an unknown pid is a no-op that must not panic or log an
        // error; the request is simply consumed.
        assert!(hub.requests.try_recv().is_err());
    }
}
