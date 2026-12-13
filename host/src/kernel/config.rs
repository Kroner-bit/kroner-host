//! Plugin config files: `plugins/<name>.config.toml`.
//!
//! The host gives every plugin a plugin-level config store without the
//! `KRONER_*` environment-variable detour: a TOML file named
//! `<plugin_name>.config.toml` next to the plugin file (in the deployed
//! `plugins/` folder, or beside the plugin file in a source layout).
//!
//! Reading is a capability (`config` in the manifest): the host parses the
//! file at load time and ships the JSON form to the plugin process only when
//! the plugin holds the capability; `HostApi::get_config` (Rust) and the
//! `config` IPC message (Python) read that snapshot. A missing file simply
//! means "no config"; a broken file is dropped with a warning (never an
//! error).

use super::plugin_host::plugin_dir;
use serde_json::Value as JsonValue;
use std::path::{Path, PathBuf};

/// Locates the config file of the plugin at `plugin_path` (file stem =
/// plugin name). Tries the deployed layout (`plugins/<name>.config.toml`)
/// first, then the plugin file's own folder (source layout).
pub fn config_path_for(plugin_path: &Path, name: &str) -> Option<PathBuf> {
    let deployed = plugin_dir().join(format!("{name}.config.toml"));
    if deployed.is_file() {
        return Some(deployed);
    }
    if let Some(dir) = plugin_path.parent() {
        let sibling = dir.join(format!("{name}.config.toml"));
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}

/// Loads and parses the plugin's config file into JSON (the wire format
/// handed to the plugin). `None` when there is no config file or it cannot
/// be parsed (warn, never fail the load).
pub fn load_config(plugin_path: &Path, name: &str) -> Option<JsonValue> {
    let path = config_path_for(plugin_path, name)?;
    load_config_at(&path)
}

fn load_config_at(path: &Path) -> Option<JsonValue> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "Plugin config: unreadable, ignoring it");
            return None;
        }
    };
    match toml::from_str::<toml::Value>(&text) {
        Ok(doc) => Some(toml_value_to_json(&doc)),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "Plugin config: invalid TOML, ignoring it");
            None
        }
    }
}

/// Converts a parsed TOML document to its JSON form (the format shipped to
/// the plugin in the `Load` message / Python `config` message). TOML has no
/// `null`; a TOML datetime becomes its RFC 3339 string.
fn toml_value_to_json(value: &toml::Value) -> JsonValue {
    match value {
        toml::Value::String(s) => JsonValue::String(s.clone()),
        toml::Value::Integer(i) => JsonValue::from(*i),
        toml::Value::Float(f) => JsonValue::from(*f),
        toml::Value::Boolean(b) => JsonValue::from(*b),
        toml::Value::Datetime(d) => JsonValue::String(d.to_string()),
        toml::Value::Array(items) => {
            JsonValue::Array(items.iter().map(toml_value_to_json).collect())
        }
        toml::Value::Table(table) => {
            let mut map = serde_json::Map::new();
            for (key, value) in table {
                map.insert(key.clone(), toml_value_to_json(value));
            }
            JsonValue::Object(map)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kroner_config_{tag}_{}", std::process::id()))
    }

    #[test]
    fn parses_config_toml_to_json() {
        let dir = temp_dir("parse");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.config.toml");
        std::fs::write(
            &path,
            "title = \"demo\"\nretries = 3\nratio = 0.5\nenabled = true\n\
             [mt5]\nserver = \"Deriv-Demo\"\nterminals = [\"C:/MT5\"]\n",
        )
        .unwrap();
        let doc = load_config_at(&path).unwrap();
        assert_eq!(doc.get("title").and_then(|v| v.as_str()), Some("demo"));
        assert_eq!(doc.get("retries").and_then(|v| v.as_i64()), Some(3));
        assert_eq!(doc.get("ratio").and_then(|v| v.as_f64()), Some(0.5));
        assert_eq!(doc.get("enabled").and_then(|v| v.as_bool()), Some(true));
        let mt5 = doc.get("mt5").unwrap();
        assert_eq!(mt5.get("server").and_then(|v| v.as_str()), Some("Deriv-Demo"));
        assert_eq!(
            mt5.get("terminals").and_then(|v| v.get(0)).and_then(|v| v.as_str()),
            Some("C:/MT5")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_or_broken_config_is_none() {
        let dir = temp_dir("missing");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load_config_at(&dir.join("nope.config.toml")), None);
        let path = dir.join("broken.config.toml");
        std::fs::write(&path, "not = = toml").unwrap();
        assert_eq!(load_config_at(&path), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn config_discovery_prefers_the_deployed_folder() {
        let name = format!("cfgplug_{}", std::process::id());
        let deployed_dir = plugin_dir();
        let _ = std::fs::create_dir_all(&deployed_dir);
        let deployed = deployed_dir.join(format!("{name}.config.toml"));
        std::fs::write(&deployed, "source = \"deployed\"\n").unwrap();

        let plugin_dir_local = temp_dir("discovery");
        std::fs::create_dir_all(&plugin_dir_local).unwrap();
        let plugin = plugin_dir_local.join(format!("{name}.py"));
        std::fs::write(&plugin, "# plugin script\n").unwrap();
        // No sibling config: the deployed folder wins.
        assert_eq!(
            config_path_for(&plugin, &name).as_deref(),
            Some(deployed.as_path())
        );
        // With the deployed file removed, the sibling next to the plugin
        // file is used (source layout).
        let sibling = plugin_dir_local.join(format!("{name}.config.toml"));
        std::fs::write(&sibling, "source = \"sibling\"\n").unwrap();
        std::fs::remove_file(&deployed).unwrap();
        assert_eq!(
            config_path_for(&plugin, &name).as_deref(),
            Some(sibling.as_path())
        );
        // Neither file present: no config at all.
        std::fs::remove_file(&sibling).unwrap();
        assert_eq!(config_path_for(&plugin, &name), None);

        let _ = std::fs::remove_dir_all(plugin_dir_local);
    }
}
