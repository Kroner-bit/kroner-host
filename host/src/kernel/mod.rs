//! Kernel modulok - Host magja
pub mod app;
pub mod dock;
pub mod docs_server;
pub mod plugin_host;
pub mod bus;
pub mod config;
pub mod hot_reload;
pub mod layout;
pub mod session;
pub mod logging;
pub mod process;
pub mod permissions;
pub mod services;

// Re-exportok a host számára. A binary crate figyelmeztet a fel nem
// használt re-exportokra, ezért itt explicitly engedélyezzük őket: a mod.rs
// feladata a kernel teljes publikus API-jának egy helyen való exportálása.
#[allow(unused_imports)]
pub use app::HostApp;
#[allow(unused_imports)]
pub use dock::{Workspace, TabContent, PanelTab, default_workspaces, workspace, add_tab};
#[allow(unused_imports)]
pub use plugin_host::{PluginManager, PluginEntry, LoadedPlugin, UiCommand, HostContext, AutostartEntry};
#[allow(unused_imports)]
pub use bus::{MessageBus, BusEvent, BusSnapshot, EdgeView, HOST_SENDER, HOST_EDGE_IDLE_TTL};
#[allow(unused_imports)]
pub use layout::{apply, to_bytes, layout_path, SavedLayout, apply_bytes};
#[allow(unused_imports)]
pub use session::{load_default, save as save_session, session_path};
#[allow(unused_imports)]
pub use permissions::{
    capabilities_for, check as check_capability, manifest_path_for, parse_manifest, ManifestCapabilities,
};
#[allow(unused_imports)]
pub use logging::{init_logging, Logging, LogBridge};
#[allow(unused_imports)]
pub use process::{ProcessRegistry, ManagedProcess};
#[allow(unused_imports)]
pub use config::{config_path_for, load_config};
#[allow(unused_imports)]
pub use hot_reload::{HotReloadConfig, hot_reload_config_for};
#[allow(unused_imports)]
pub use services::{
    BusSnapshotMsg, EdgeMsg, LoadedView, PluginEntryView, PluginRegistry, ProcessRow,
    ProcessSnapshot, ServiceHub,
};
