//! Capability-based permissions for plugins.
//!
//! A capability is a named permission a plugin must hold before the host
//! serves the matching `HostApi` call (and the matching runner/IPC message).
//! Capabilities are declared in the plugin's `plugin.toml` under a
//! `[capabilities]` section; by default a plugin has none of them
//! (**deny by default**), so a missing manifest grants nothing.
//!
//! List-shaped capabilities (`bus_publish`, `bus_subscribe`, `fs_read`,
//! `fs_write`, `network_connect`, `network_listen`) carry the allowed scopes
//! (topics, paths, hosts) in the manifest; the capability itself is granted
//! when its list is non-empty. Scope-level enforcement is a later phase.

use std::fmt;

/// A named permission a plugin must hold to call the matching host API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    // Bus
    /// `publish` / `bus.publish`.
    BusPublish,
    /// `subscribe` / `bus.subscribe`.
    BusSubscribe,

    // UI
    /// `open_webview_panel` and `render_panel`.
    WebView,
    /// `register_menu_item`.
    MenuItem,
    /// Future toast/notification API.
    Notification,

    // Process
    /// `register_process` (and unregistering a registered process).
    ProcessSpawn,
    /// Killing a process through a future kill API.
    ProcessKill,

    // Filesystem
    /// Reading files (sandboxed).
    FsRead,
    /// Writing files (sandboxed).
    FsWrite,

    // Network
    /// Outbound connections.
    NetworkConnect,
    /// Inbound listeners.
    NetworkListen,

    // System
    /// System information access.
    SystemInfo,
    /// Clipboard read/write.
    Clipboard,

    // Config
    /// Reading the plugin's own `plugins/<name>.config.toml` through
    /// `get_config` (the file is only shipped to granted plugins).
    Config,
}

/// Every capability, in a stable order (used for manifest round-trips).
pub const ALL_CAPABILITIES: [Capability; 14] = [
    Capability::BusPublish,
    Capability::BusSubscribe,
    Capability::WebView,
    Capability::MenuItem,
    Capability::Notification,
    Capability::ProcessSpawn,
    Capability::ProcessKill,
    Capability::FsRead,
    Capability::FsWrite,
    Capability::NetworkConnect,
    Capability::NetworkListen,
    Capability::SystemInfo,
    Capability::Clipboard,
    Capability::Config,
];

impl Capability {
    /// The wire/manifest name of this capability, e.g. `"webview"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::BusPublish => "bus.publish",
            Capability::BusSubscribe => "bus.subscribe",
            Capability::WebView => "webview",
            Capability::MenuItem => "menu.item",
            Capability::Notification => "notification",
            Capability::ProcessSpawn => "process.spawn",
            Capability::ProcessKill => "process.kill",
            Capability::FsRead => "fs.read",
            Capability::FsWrite => "fs.write",
            Capability::NetworkConnect => "network.connect",
            Capability::NetworkListen => "network.listen",
            Capability::SystemInfo => "system.info",
            Capability::Clipboard => "clipboard",
            Capability::Config => "config",
        }
    }

    /// Parses a capability from its [`as_str`](Self::as_str) name.
    pub fn from_name(name: &str) -> Option<Self> {
        ALL_CAPABILITIES.iter().copied().find(|c| c.as_str() == name)
    }

    /// The `[capabilities]` manifest key that grants this capability.
    pub fn manifest_key(self) -> &'static str {
        match self {
            Capability::BusPublish => "bus_publish",
            Capability::BusSubscribe => "bus_subscribe",
            Capability::WebView => "webview",
            Capability::MenuItem => "menu_item",
            Capability::Notification => "notification",
            Capability::ProcessSpawn => "process_spawn",
            Capability::ProcessKill => "process_kill",
            Capability::FsRead => "fs_read",
            Capability::FsWrite => "fs_write",
            Capability::NetworkConnect => "network_connect",
            Capability::NetworkListen => "network_listen",
            Capability::SystemInfo => "system_info",
            Capability::Clipboard => "clipboard",
            Capability::Config => "config",
        }
    }

    /// Parses a capability from its [`manifest_key`](Self::manifest_key).
    pub fn from_manifest_key(key: &str) -> Option<Self> {
        ALL_CAPABILITIES
            .iter()
            .copied()
            .find(|c| c.manifest_key() == key)
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for Capability {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Capability::from_name(name).ok_or_else(|| format!("unknown capability: {name}"))
    }
}

/// Serialised as its dotted string name (`"bus.publish"`), which is also the
/// format used in `plugins.session.json`.
impl serde::Serialize for Capability {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for Capability {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Capability::from_name(&name)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown capability: {name}")))
    }
}

/// OpenAPI schema for [`Capability`]: a string enum of the dotted names
/// (`"bus.publish"`, `"webview"`, ...), matching the custom serde impl.
#[cfg(feature = "openapi")]
impl utoipa::PartialSchema for Capability {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::SchemaType::String)
            .enum_values(Some(ALL_CAPABILITIES.map(|c| c.as_str())))
            .into()
    }
}

#[cfg(feature = "openapi")]
impl utoipa::ToSchema<'_> for Capability {
    fn schema() -> (
        &'static str,
        utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>,
    ) {
        ("Capability", <Self as utoipa::PartialSchema>::schema())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for cap in ALL_CAPABILITIES {
            assert_eq!(Capability::from_name(cap.as_str()), Some(cap));
            assert_eq!(cap.as_str().parse::<Capability>(), Ok(cap));
        }
        assert_eq!(Capability::from_name("nope"), None);
        assert!("nope".parse::<Capability>().is_err());
    }

    #[test]
    fn serialises_as_its_name() {
        assert_eq!(serde_json::to_string(&Capability::WebView).unwrap(), "\"webview\"");
        assert_eq!(
            serde_json::from_str::<Capability>("\"bus.publish\"").unwrap(),
            Capability::BusPublish
        );
        assert!(serde_json::from_str::<Capability>("\"hax\"").is_err());
    }

    #[test]
    fn manifest_keys_are_unique_and_cover_everything() {
        for cap in ALL_CAPABILITIES {
            assert_eq!(Capability::from_manifest_key(cap.manifest_key()), Some(cap));
        }
    }
}
