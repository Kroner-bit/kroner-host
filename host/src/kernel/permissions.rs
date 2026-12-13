//! Capability-based permissions for plugins (Phase 4).
//!
//! Every plugin's capabilities come from its `plugin.toml` `[capabilities]`
//! section (or the saved session when the manifest is gone). The host checks
//! the required capability before serving any plugin request - runner
//! message or Python IPC message - and denies the call with an `EPERM` log
//! line when the capability is missing. **Deny by default**: a plugin
//! without a manifest (or without the matching key) has no capabilities.
//!
//! List-shaped capabilities (`bus_publish`, `bus_subscribe`, `fs_read`,
//! `fs_write`, `network_connect`, `network_listen`) also carry their allowed
//! scopes (topics, paths, hosts) in the manifest for later, scope-level
//! enforcement; the capability itself is granted when the list is non-empty.

use kroner_plugin_api::{Capability, PythonIpcMessage, RunnerMessage, ALL_CAPABILITIES};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The `[capabilities]` section of a plugin's `plugin.toml`. Missing keys
/// deny the matching capability (`bool` fields default to `false`, list
/// fields to empty).
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct ManifestCapabilities {
    /// Allowed bus publish topics (non-empty => [`Capability::BusPublish`]).
    pub bus_publish: Vec<String>,
    /// Allowed bus subscribe topics (non-empty => [`Capability::BusSubscribe`]).
    pub bus_subscribe: Vec<String>,
    pub webview: bool,
    pub menu_item: bool,
    pub notification: bool,
    pub process_spawn: bool,
    pub process_kill: bool,
    /// Sandboxed read roots (non-empty => [`Capability::FsRead`]).
    pub fs_read: Vec<String>,
    /// Sandboxed write roots (non-empty => [`Capability::FsWrite`]).
    pub fs_write: Vec<String>,
    /// Allowed outbound hosts (non-empty => [`Capability::NetworkConnect`]).
    pub network_connect: Vec<String>,
    /// Allowed inbound listeners (non-empty => [`Capability::NetworkListen`]).
    pub network_listen: Vec<String>,
    pub system_info: bool,
    pub clipboard: bool,

    /// Reading the plugin's own `plugins/<name>.config.toml` through
    /// `get_config` (Rust) / the `config` push message (Python).
    pub config: bool,

    /// Legacy keys from the pre-Phase-4 manifests; kept so old manifests
    /// keep their grants. `filesystem = ["read:logs", "write:logs"]` maps to
    /// `fs_read` / `fs_write`, `network = [...]` maps to `network_connect`.
    pub filesystem: Vec<String>,
    pub network: Vec<String>,
}

impl ManifestCapabilities {
    /// True when the manifest grants `capability`.
    pub fn grants(&self, capability: Capability) -> bool {
        match capability {
            Capability::BusPublish => !self.bus_publish.is_empty(),
            Capability::BusSubscribe => !self.bus_subscribe.is_empty(),
            Capability::WebView => self.webview,
            Capability::MenuItem => self.menu_item,
            Capability::Notification => self.notification,
            Capability::ProcessSpawn => self.process_spawn,
            Capability::ProcessKill => self.process_kill,
            Capability::FsRead => {
                !self.fs_read.is_empty()
                    || self.filesystem.iter().any(|s| s.starts_with("read:"))
            }
            Capability::FsWrite => {
                !self.fs_write.is_empty()
                    || self.filesystem.iter().any(|s| s.starts_with("write:"))
            }
            Capability::NetworkConnect => {
                !self.network_connect.is_empty() || !self.network.is_empty()
            }
            Capability::NetworkListen => !self.network_listen.is_empty(),
            Capability::SystemInfo => self.system_info,
            Capability::Clipboard => self.clipboard,
            Capability::Config => self.config,
        }
    }

    /// Every capability this manifest grants, in a stable order.
    pub fn granted(&self) -> Vec<Capability> {
        ALL_CAPABILITIES
            .iter()
            .copied()
            .filter(|c| self.grants(*c))
            .collect()
    }
}

/// Locates the manifest of a plugin file: `<stem>.plugin.toml` next to it
/// (the deployed layout), `<stem>/plugin.toml` (a plugin folder), or — when
/// the file is named like its folder (`py_demo/py_demo.py`) — a shared
/// `plugin.toml` in that folder.
pub fn manifest_path_for(plugin_path: &Path) -> Option<PathBuf> {
    let stem = plugin_path.file_stem()?.to_string_lossy().into_owned();
    let dir = plugin_path.parent()?;
    let sibling = dir.join(format!("{stem}.plugin.toml"));
    if sibling.is_file() {
        return Some(sibling);
    }
    let in_subdir = dir.join(&stem).join("plugin.toml");
    if in_subdir.is_file() {
        return Some(in_subdir);
    }
    let dir_name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
    if dir_name.as_deref() == Some(stem.as_str()) {
        let shared = dir.join("plugin.toml");
        if shared.is_file() {
            return Some(shared);
        }
    }
    None
}

/// The parsed `plugin.toml`: only its `[capabilities]` table matters here.
#[derive(Debug, Default, Deserialize)]
struct ManifestFile {
    #[serde(default)]
    capabilities: ManifestCapabilities,
}

/// Parses a `plugin.toml`. A missing or broken manifest is an empty set
/// (deny by default), never an error.
pub fn parse_manifest(manifest_path: &Path) -> ManifestCapabilities {
    let text = match std::fs::read_to_string(manifest_path) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!(path = %manifest_path.display(), error = %e, "Capability manifest: unreadable, denying everything");
            return ManifestCapabilities::default();
        }
    };
    match toml::from_str::<ManifestFile>(&text) {
        Ok(file) => file.capabilities,
        Err(e) => {
            tracing::warn!(path = %manifest_path.display(), error = %e, "Capability manifest: invalid TOML, denying everything");
            ManifestCapabilities::default()
        }
    }
}

/// The capabilities granted to the plugin at `plugin_path`: parsed from its
/// manifest, or an empty set when there is none.
pub fn capabilities_for(plugin_path: &Path) -> Vec<Capability> {
    match manifest_path_for(plugin_path) {
        Some(manifest) => parse_manifest(&manifest).granted(),
        None => {
            tracing::debug!(
                path = %plugin_path.display(),
                "No plugin.toml manifest found; denying every capability"
            );
            Vec::new()
        }
    }
}

/// The capability a plugin request requires, if any. Shared by the runner
/// (Rust plugin) and Python IPC paths so both enforce the same policy.
pub fn required_capability(msg: &RunnerMessage) -> Option<Capability> {
    match msg {
        RunnerMessage::Publish { .. } => Some(Capability::BusPublish),
        RunnerMessage::Subscribe { .. } => Some(Capability::BusSubscribe),
        // A bus request is "publish with a reply-to envelope": the same
        // publish capability guards it.
        RunnerMessage::BusRequest { .. } => Some(Capability::BusPublish),
        RunnerMessage::RegisterProcess { .. } => Some(Capability::ProcessSpawn),
        RunnerMessage::UnregisterProcess { .. } => Some(Capability::ProcessSpawn),
        RunnerMessage::OpenWebview { .. } => Some(Capability::WebView),
        RunnerMessage::RenderPanel { .. } => Some(Capability::WebView),
        // Closing one of the plugin's own panels is harmless; the API never
        // touches another plugin's panels.
        RunnerMessage::ClosePanel { .. } => None,
        RunnerMessage::MenuItem { .. } => Some(Capability::MenuItem),
        // Host-to-runner messages never arrive from a plugin.
        RunnerMessage::Loaded { .. }
        | RunnerMessage::Load { .. }
        | RunnerMessage::BusEvent { .. }
        | RunnerMessage::Shutdown => None,
    }
}

/// The capability a Python IPC message requires, if any.
pub fn required_capability_ipc(msg: &PythonIpcMessage) -> Option<Capability> {
    match msg {
        PythonIpcMessage::BusPublish { .. } => Some(Capability::BusPublish),
        PythonIpcMessage::BusSubscribe { .. } => Some(Capability::BusSubscribe),
        PythonIpcMessage::BusRequest { .. } => Some(Capability::BusPublish),
        PythonIpcMessage::RegisterProcess { .. } => Some(Capability::ProcessSpawn),
        PythonIpcMessage::UnregisterProcess { .. } => Some(Capability::ProcessSpawn),
        PythonIpcMessage::OpenWebview { .. } => Some(Capability::WebView),
        PythonIpcMessage::UiRender { .. } => Some(Capability::WebView),
        PythonIpcMessage::ClosePanel { .. } => None,
        PythonIpcMessage::MenuItem { .. } => Some(Capability::MenuItem),
        // Legacy plain-text panel = a native panel render.
        PythonIpcMessage::UiText { .. } => Some(Capability::WebView),
        // Host -> plugin direction.
        PythonIpcMessage::BusEvent { .. } => None,
        PythonIpcMessage::Config { .. } => None,
    }
}

/// Checks `capability` against the plugin's granted set and logs a denial
/// with the plugin name. Returns true when the call may proceed.
pub fn check(plugin: &str, granted: &[Capability], capability: Capability) -> bool {
    if granted.contains(&capability) {
        return true;
    }
    tracing::warn!(
        plugin = %plugin,
        capability = %capability.as_str(),
        "EPERM: capability denied"
    );
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(text: &str) -> ManifestCapabilities {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn deny_by_default() {
        let caps = ManifestCapabilities::default();
        for cap in ALL_CAPABILITIES {
            assert!(!caps.grants(cap), "{cap} must be denied by default");
        }
        assert!(caps.granted().is_empty());
    }

    #[test]
    fn bool_keys_grant_their_capability() {
        let caps = manifest("webview = true\nmenu_item = true\nsystem_info = true\n");
        assert!(caps.grants(Capability::WebView));
        assert!(caps.grants(Capability::MenuItem));
        assert!(caps.grants(Capability::SystemInfo));
        assert!(!caps.grants(Capability::Clipboard));
    }

    #[test]
    fn list_keys_grant_when_non_empty() {
        let caps = manifest(
            "bus_publish = [\"demo.topic\"]\nbus_subscribe = []\nfs_write = [\"data\"]\n",
        );
        assert!(caps.grants(Capability::BusPublish));
        assert!(!caps.grants(Capability::BusSubscribe));
        assert!(caps.grants(Capability::FsWrite));
        assert!(!caps.grants(Capability::FsRead));
    }

    #[test]
    fn legacy_filesystem_and_network_keys_still_work() {
        let caps = manifest("filesystem = [\"read:logs\", \"write:logs\"]\nnetwork = [\"api.example.com\"]\n");
        assert!(caps.grants(Capability::FsRead));
        assert!(caps.grants(Capability::FsWrite));
        assert!(caps.grants(Capability::NetworkConnect));
        assert!(!caps.grants(Capability::NetworkListen));
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let caps = manifest("root = true\nfs_read = [\"x\"]\nsudo = true\n");
        assert!(caps.grants(Capability::FsRead));
        assert!(caps.granted().len() == 1);
    }

    #[test]
    fn capabilities_are_read_from_the_capabilities_table() {
        // A real manifest nests the keys under `[capabilities]`, next to
        // unrelated tables that must be ignored.
        let file: ManifestFile = toml::from_str(
            "name = \"log_viewer\"\n\
             [capabilities]\n\
             bus_subscribe = [\"log.line\"]\n\
             webview = true\n\n\
             [ui]\n\
             default_panel = \"Logs\"\n\n\
             [dependencies]\n\
             plugin_api = \"1.1\"\n",
        )
        .unwrap();
        let caps = file.capabilities;
        assert!(caps.grants(Capability::WebView));
        assert!(caps.grants(Capability::BusSubscribe));
        assert!(!caps.grants(Capability::Clipboard));
    }

    #[test]
    fn manifest_discovery_finds_deployed_and_source_layouts() {
        let dir = std::env::temp_dir().join(format!("kroner_caps_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let deployed = dir.join("demo.plugin.toml");
        std::fs::write(&deployed, "webview = true\n").unwrap();
        assert_eq!(
            manifest_path_for(&dir.join("demo.dll")).as_deref(),
            Some(deployed.as_path())
        );
        assert_eq!(manifest_path_for(&dir.join("other.dll")), None);

        let subdir = dir.join("demo2");
        std::fs::create_dir_all(&subdir).unwrap();
        let source = subdir.join("plugin.toml");
        std::fs::write(&source, "webview = true\n").unwrap();
        assert_eq!(
            manifest_path_for(&subdir.join("demo2.py")).as_deref(),
            Some(source.as_path())
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn broken_manifest_denies_everything() {
        let dir = std::env::temp_dir().join(format!("kroner_caps_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("broken.plugin.toml");
        std::fs::write(&manifest, "webview = = = not toml").unwrap();
        let caps = parse_manifest(&manifest);
        assert!(caps.granted().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn runner_messages_map_to_capabilities() {
        let publish = RunnerMessage::Publish {
            topic: "t".into(),
            payload: String::new(),
        };
        assert_eq!(required_capability(&publish), Some(Capability::BusPublish));
        assert_eq!(
            required_capability(&RunnerMessage::Subscribe { topic: "t".into() }),
            Some(Capability::BusSubscribe)
        );
        assert_eq!(
            required_capability(&RunnerMessage::OpenWebview {
                panel_id: "p".into(),
                title: "t".into(),
                url_or_html: "u".into(),
                is_html: true,
            }),
            Some(Capability::WebView)
        );
        assert_eq!(
            required_capability(&RunnerMessage::RenderPanel {
                panel_id: "p".into(),
                title: "t".into(),
                root: kroner_plugin_api::UiNode::Separator,
            }),
            Some(Capability::WebView)
        );
        assert_eq!(
            required_capability(&RunnerMessage::MenuItem {
                item_id: "i".into(),
                label: "l".into(),
                panel_id: String::new(),
            }),
            Some(Capability::MenuItem)
        );
        assert_eq!(
            required_capability(&RunnerMessage::RegisterProcess {
                pid: 1,
                name: "n".into(),
                metadata: None,
            }),
            Some(Capability::ProcessSpawn)
        );
        assert_eq!(
            required_capability(&RunnerMessage::BusRequest {
                topic: "t".into(),
                payload: String::new(),
                reply_topic: "r".into(),
                request_id: "req-1".into(),
            }),
            Some(Capability::BusPublish)
        );
        assert_eq!(
            required_capability(&RunnerMessage::ClosePanel { panel_id: "p".into() }),
            None
        );
        assert_eq!(
            required_capability(&RunnerMessage::Load {
                path: "p".into(),
                capabilities: Vec::new(),
                config: serde_json::Value::Null,
            }),
            None
        );
    }

    #[test]
    fn ipc_messages_map_to_capabilities() {
        assert_eq!(
            required_capability_ipc(&PythonIpcMessage::BusPublish {
                topic: "t".into(),
                payload: serde_json::json!({}),
            }),
            Some(Capability::BusPublish)
        );
        assert_eq!(
            required_capability_ipc(&PythonIpcMessage::UiText {
                panel_id: "p".into(),
                text: "t".into(),
            }),
            Some(Capability::WebView)
        );
        assert_eq!(
            required_capability_ipc(&PythonIpcMessage::ClosePanel { panel_id: "p".into() }),
            None
        );
    }

    #[test]
    fn check_denies_and_reports_the_capability() {
        assert!(check("demo", &[Capability::WebView], Capability::WebView));
        assert!(!check("demo", &[], Capability::WebView));
        assert!(!check("demo", &[Capability::BusPublish], Capability::WebView));
    }

    #[test]
    fn config_capability_is_deny_by_default() {
        // A manifest without the `config` key grants nothing new.
        let caps = manifest("webview = true\n");
        assert!(!caps.grants(Capability::Config));
        let caps = manifest("webview = true\nconfig = true\n");
        assert!(caps.grants(Capability::Config));
    }
}
