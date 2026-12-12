//! Session persistence: which plugins were loaded, saved as a JSON list in
//! `plugins.session.json` next to the executable. The host reloads them at
//! startup so plugins and their windows survive a restart. Each entry also
//! records the capabilities the plugin was granted, so autostart restores
//! the plugin with exactly the permissions it had (deny by default: an
//! entry without capabilities, or an unknown capability name, grants
//! nothing).

use std::path::{Path, PathBuf};

/// One saved plugin: its path plus the capability names it held.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SessionPlugin {
    pub path: PathBuf,
    /// String form of [`kroner_plugin_api::Capability`] values.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// Either a full session entry or a legacy plain path (old session files
/// were just a list of paths).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum SessionEntry {
    Plugin(SessionPlugin),
    Legacy(PathBuf),
}

pub fn session_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("plugins.session.json")))
        .unwrap_or_else(|| PathBuf::from("plugins.session.json"))
}

/// Reads the saved plugin entries. Missing or broken file: empty list.
/// Legacy files (plain paths) load with no capabilities.
pub fn load(path: &Path) -> Vec<SessionPlugin> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<SessionEntry>>(&text) {
        Ok(entries) => entries
            .into_iter()
            .map(|entry| match entry {
                SessionEntry::Plugin(plugin) => plugin,
                SessionEntry::Legacy(path) => SessionPlugin {
                    path,
                    capabilities: Vec::new(),
                },
            })
            .collect(),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "Plugin session file is invalid, ignoring it");
            Vec::new()
        }
    }
}

/// Reads the saved plugin entries from the default location.
pub fn load_default() -> Vec<SessionPlugin> {
    load(&session_path())
}

/// Saves the plugin entries (paths and capabilities).
pub fn save(path: &Path, plugins: &[SessionPlugin]) {
    match serde_json::to_string_pretty(plugins) {
        Ok(text) => {
            if let Err(e) = std::fs::write(path, text) {
                tracing::warn!(path = %path.display(), error = %e, "Could not save the plugin session");
            }
        }
        Err(e) => tracing::warn!(error = %e, "Could not serialise the plugin session"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_entries_round_trip_with_capabilities() {
        let path = std::env::temp_dir().join("kroner_session_test.json");
        let entries = vec![
            SessionPlugin {
                path: PathBuf::from("plugins/a.dll"),
                capabilities: vec!["webview".into(), "bus.publish".into()],
            },
            SessionPlugin {
                path: PathBuf::from("plugins/b.py"),
                capabilities: Vec::new(),
            },
        ];
        save(&path, &entries);
        assert_eq!(load(&path), entries);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn legacy_plain_path_files_still_load() {
        let path = std::env::temp_dir().join("kroner_session_legacy.json");
        std::fs::write(&path, "[\"plugins/a.dll\", \"plugins/b.py\"]").unwrap();
        let entries = load(&path);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, PathBuf::from("plugins/a.dll"));
        assert!(entries[0].capabilities.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_or_broken_file_gives_empty_list() {
        let path = std::env::temp_dir().join("kroner_session_test_missing.json");
        let _ = std::fs::remove_file(&path);
        assert!(load(&path).is_empty());
        std::fs::write(&path, "not json").unwrap();
        assert!(load(&path).is_empty());
        let _ = std::fs::remove_file(path);
    }
}
