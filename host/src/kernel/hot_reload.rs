//! Hot reload (Phase 5).
//!
//! Watches the source of every loaded plugin and, when it changes, rebuilds
//! the plugin and restarts it without touching the host:
//!
//! ```text
//! file event (notify) -> debounce (500 ms default) -> build
//!   build ok   -> stage new file (rollback point) -> unload (panels stay)
//!              -> wait for the old process to exit -> install -> load
//!   build fail -> error in log + UI, plugin is NOT unloaded (rollback)
//! ```
//!
//! Configuration lives in the plugin's `plugin.toml`:
//!
//! ```toml
//! [hot_reload]
//! enabled = true
//! debounce_ms = 500
//! cargo_args = ["--release"]
//! watch_paths = []           # empty = the whole crate / the script itself
//! ignore_paths = ["target", ".git"]
//! ```
//!
//! Rust plugins are rebuilt with `cargo build` in their crate directory
//! (resolved next to the manifest, or under the workspace root). The built
//! artifact is copied over the deployed plugin file only after the previous
//! plugin process exited, because Windows keeps the DLL locked while it is
//! loaded. Python plugins are syntax-checked with `python -m py_compile` and
//! then simply restarted.
//!
//! The manager never blocks the UI thread: builds, process waits and file
//! swaps all run on background threads and report back through channels that
//! [`PluginManager::poll_hot_reload`](super::plugin_host::PluginManager) drains once per frame.

use super::permissions::manifest_path_for;
use super::plugin_host::LoadedPlugin;
use crossbeam_channel::{unbounded, Receiver, Sender};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Default file watcher debounce.
const DEFAULT_DEBOUNCE_MS: u64 = 500;
/// Shortest debounce accepted from a manifest (guards against zero/negative).
const MIN_DEBOUNCE_MS: u64 = 50;
/// How long the swap thread waits for the old plugin process to exit.
const PROCESS_EXIT_TIMEOUT: Duration = Duration::from_millis(3000);
/// Extra grace after a process exit, so the OS releases file locks.
const EXIT_GRACE: Duration = Duration::from_millis(150);

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Effective hot reload configuration of one plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct HotReloadConfig {
    pub enabled: bool,
    pub debounce: Duration,
    /// Extra `cargo build` arguments (`--release` by default).
    pub cargo_args: Vec<String>,
    /// Explicit watch roots relative to the crate / script directory.
    /// `None` watches the whole Rust crate or the Python script's folder.
    pub watch_paths: Option<Vec<String>>,
    /// Path components excluded from triggering (never watched through).
    pub ignore_paths: Vec<String>,
}

impl Default for HotReloadConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            debounce: Duration::from_millis(DEFAULT_DEBOUNCE_MS),
            cargo_args: vec!["--release".to_string()],
            watch_paths: None,
            ignore_paths: vec!["target".to_string(), ".git".to_string()],
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct HotReloadSection {
    enabled: Option<bool>,
    debounce_ms: Option<u64>,
    cargo_args: Option<Vec<String>>,
    watch_paths: Option<Vec<String>>,
    ignore_paths: Option<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ManifestWithHotReload {
    hot_reload: HotReloadSection,
}

/// Parses the `[hot_reload]` section of the plugin's `plugin.toml`. A missing
/// or broken manifest yields the defaults (enabled, 500 ms debounce).
pub fn hot_reload_config_for(plugin_path: &Path) -> HotReloadConfig {
    let Some(manifest) = manifest_path_for(plugin_path) else {
        return HotReloadConfig::default();
    };
    let Ok(text) = std::fs::read_to_string(&manifest) else {
        return HotReloadConfig::default();
    };
    let Ok(file) = toml::from_str::<ManifestWithHotReload>(&text) else {
        tracing::warn!(
            path = %manifest.display(),
            "Hot reload: unreadable plugin.toml, using default hot reload settings"
        );
        return HotReloadConfig::default();
    };
    let section = file.hot_reload;
    let mut config = HotReloadConfig::default();
    if let Some(enabled) = section.enabled {
        config.enabled = enabled;
    }
    if let Some(ms) = section.debounce_ms {
        config.debounce = Duration::from_millis(ms.max(MIN_DEBOUNCE_MS));
    }
    if let Some(args) = section.cargo_args {
        config.cargo_args = args;
    }
    if let Some(paths) = section.watch_paths {
        config.watch_paths = Some(paths);
    }
    if let Some(paths) = section.ignore_paths {
        config.ignore_paths = paths;
    }
    config
}

// ---------------------------------------------------------------------------
// Path resolution
// ---------------------------------------------------------------------------

/// Finds the cargo crate directory of a Rust plugin.
///
/// 1. When a `Cargo.toml` sits next to the manifest, that directory is the
///    crate (source layout: the plugin folder is the crate).
/// 2. Otherwise (deployed layout: `<target>/plugins/<name>.plugin.toml`) the
///    manifest's directory is walked up to the nearest workspace root and a
///    crate named after the plugin is searched under `plugins/<name>`,
///    `examples/<name>` or the root itself.
pub fn crate_dir_for(plugin_path: &Path, name: &str) -> Option<PathBuf> {
    let manifest = manifest_path_for(plugin_path)?;
    let dir = manifest.parent()?;
    if dir.join("Cargo.toml").is_file() {
        return Some(dir.to_path_buf());
    }
    let mut ancestor = dir.to_path_buf();
    for _ in 0..8 {
        if !ancestor.pop() {
            break;
        }
        if !ancestor.join("Cargo.toml").is_file() {
            continue;
        }
        for sub in ["plugins", "examples", ""] {
            let candidate = if sub.is_empty() {
                ancestor.join(name)
            } else {
                ancestor.join(sub).join(name)
            };
            if candidate.join("Cargo.toml").is_file() {
                return Some(candidate);
            }
        }
        return None;
    }
    None
}

/// The build output directories a crate's cdylib can land in, most likely
/// first: `CARGO_TARGET_DIR`, the workspace root's `target`, the crate-local
/// `target`.
fn artifact_candidates(crate_dir: &Path, name: &str, cargo_args: &[String]) -> Vec<PathBuf> {
    let profile = if cargo_args.iter().any(|a| a == "--release") {
        "release"
    } else {
        "debug"
    };
    let ext = if cfg!(windows) { "dll" } else { "so" };
    let file = format!("{name}.{ext}");
    let mut out = Vec::new();
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        out.push(PathBuf::from(dir).join(profile).join(&file));
    }
    if let Some(root) = workspace_target_root(crate_dir) {
        out.push(root.join(profile).join(&file));
    }
    out.push(crate_dir.join("target").join(profile).join(&file));
    out
}

/// Walks up from `crate_dir` to the nearest ancestor whose `Cargo.toml`
/// declares a `[workspace]`; falls back to the nearest ancestor manifest.
fn workspace_target_root(crate_dir: &Path) -> Option<PathBuf> {
    let mut fallback = None;
    let mut ancestor = crate_dir.to_path_buf();
    for _ in 0..10 {
        if !ancestor.pop() {
            break;
        }
        let manifest = ancestor.join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            if text.contains("[workspace]") {
                return Some(ancestor.join("target"));
            }
            if fallback.is_none() {
                fallback = Some(ancestor.join("target"));
            }
        }
    }
    fallback
}

// ---------------------------------------------------------------------------
// Build pipeline
// ---------------------------------------------------------------------------

/// Keeps only the last `max_lines` lines of compiler output.
fn tail(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

/// Builds a Rust plugin (`cargo build` in its crate directory). Returns the
/// freshly built artifact that has to be installed over the plugin file.
pub fn build_rust(plugin_path: &Path, name: &str, config: &HotReloadConfig) -> Result<PathBuf, String> {
    let crate_dir = crate_dir_for(plugin_path, name).ok_or_else(|| {
        format!(
            "no cargo crate found for plugin '{name}': a crate named '{name}' must exist \
             next to the manifest or under the workspace root (plugins/<name>, examples/<name>)"
        )
    })?;
    tracing::info!(crate_dir = %crate_dir.display(), args = ?config.cargo_args, "Hot reload: cargo build");
    let mut command = Command::new("cargo");
    command.arg("build").args(&config.cargo_args).current_dir(&crate_dir);
    super::plugin_host::no_window(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("cargo build failed to start: {e}"))?;
    if !output.status.success() {
        return Err(tail(&String::from_utf8_lossy(&output.stderr), 40));
    }
    for candidate in artifact_candidates(&crate_dir, name, &config.cargo_args) {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err("cargo build succeeded but no built plugin artifact was found".to_string())
}

/// Syntax-checks a Python plugin (`python -m py_compile`). A syntax error
/// keeps the currently running plugin untouched.
pub fn check_python(plugin_path: &Path) -> Result<(), String> {
    let (program, prefix) = super::plugin_host::find_python_interpreter()
        .ok_or_else(|| "no working Python interpreter found (python / py -3 / python3)".to_string())?;
    let mut command = Command::new(&program);
    command.args(&prefix).arg("-m").arg("py_compile").arg(plugin_path);
    super::plugin_host::no_window(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("python -m py_compile failed to start: {e}"))?;
    if !output.status.success() {
        return Err(tail(&String::from_utf8_lossy(&output.stderr), 40));
    }
    Ok(())
}

/// Copies `source` next to `plugin_path` under a temp name. Staging happens
/// while the old plugin still runs, so a failed staging can never unload it.
fn stage_copy(source: &Path, plugin_path: &Path, tag: &str) -> Result<PathBuf, String> {
    let file_name = plugin_path.file_name().ok_or("invalid plugin path")?;
    let target = plugin_path.with_file_name(format!("{}.{}.tmp", file_name.to_string_lossy(), tag));
    std::fs::copy(source, &target).map_err(|e| format!("could not stage '{}': {e}", target.display()))?;
    Ok(target)
}

/// Stages the rebuilt artifact (Rust) plus a backup of the current plugin
/// file. Both land next to the plugin as `<name>.<tag>.tmp` files.
pub fn stage_reload_files(
    artifact: Option<&Path>,
    plugin_path: &Path,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    let Some(artifact) = artifact else {
        return Ok((None, None)); // Python plugins have nothing to stage.
    };
    let staged_new = stage_copy(artifact, plugin_path, "hotreload-new")?;
    let staged_old = stage_copy(plugin_path, plugin_path, "hotreload-old").ok();
    Ok((Some(staged_new), staged_old))
}

/// Installs the staged build over the plugin file. Only safe once the old
/// plugin process exited (Windows keeps a loaded DLL locked).
pub fn install_staged(staged: Option<&Path>, plugin_path: &Path) -> Result<(), String> {
    if let Some(staged) = staged {
        std::fs::copy(staged, plugin_path)
            .map_err(|e| format!("could not install the rebuilt plugin: {e}"))?;
        let _ = std::fs::remove_file(staged);
    }
    Ok(())
}

/// Rolls back to the backed-up previous plugin file after a failed install.
pub fn restore_backup(backup: Option<&Path>, plugin_path: &Path) {
    if let Some(backup) = backup {
        let _ = std::fs::copy(backup, plugin_path);
    }
}

/// Removes the staging temp files of a plugin.
pub fn cleanup_temps(plugin_path: &Path) {
    let Some(name) = plugin_path.file_name() else { return };
    let base = name.to_string_lossy();
    for tag in ["hotreload-new", "hotreload-old"] {
        let _ = std::fs::remove_file(plugin_path.with_file_name(format!("{base}.{tag}.tmp")));
    }
}

/// Blocks until the plugin process left the process registry, force-killing
/// it after a timeout. Runs on the swap thread, never on the UI thread.
pub fn wait_process_gone(processes: &super::process::ProcessRegistry, pid: u32) {
    let deadline = Instant::now() + PROCESS_EXIT_TIMEOUT;
    loop {
        if !processes.list().iter().any(|p| p.pid == pid) {
            break;
        }
        if Instant::now() >= deadline {
            tracing::warn!(pid = pid, "Hot reload: plugin process did not exit in time, killing it");
            processes.kill_process(pid);
            std::thread::sleep(EXIT_GRACE);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(EXIT_GRACE);
}

// ---------------------------------------------------------------------------
// Watcher
// ---------------------------------------------------------------------------

/// One plugin whose sources are being watched.
struct Watched {
    is_python: bool,
    /// Explicit `watch_paths` were configured: every file under a root
    /// triggers, not only `.rs` / `.toml` / the script itself.
    explicit_watch: bool,
    config: HotReloadConfig,
    /// Watched roots (crate dir recursive, or the script's folder).
    roots: Vec<PathBuf>,
    /// For Python plugins without explicit watch paths: the file names that
    /// trigger (the script and, when present, its manifest).
    filter_names: Vec<String>,
}

/// A debounced change that is ready to be rebuilt (identified by plugin key).
#[derive(Debug, Clone)]
pub struct Trigger {
    pub key: String,
}

/// A finished build, sent back from a background thread.
pub struct BuildOutcome {
    pub key: String,
    pub name: String,
    pub result: Result<Option<PathBuf>, String>,
}

/// A finished unload/install step, sent back from a background thread.
pub struct SwapDone {
    pub key: String,
    pub result: Result<(), String>,
}

/// Owns the file watcher, the debounce buffer and the build/swap channels.
/// The [`PluginManager`](super::plugin_host::PluginManager) drives it once
/// per frame and owns the reload state machine.
pub struct HotReloadManager {
    /// Global switch, toggled from the Plugin Manager panel.
    enabled: bool,
    watcher: Option<RecommendedWatcher>,
    events_tx: Sender<PathBuf>,
    events_rx: Receiver<PathBuf>,
    watched: HashMap<String, Watched>,
    /// Reference counts of registered roots: two Python plugins may share a
    /// folder, so a root is unwatched only when its last user goes away.
    root_counts: HashMap<PathBuf, usize>,
    /// (path -> (plugin key, first seen))
    pending: HashMap<PathBuf, (String, Instant)>,
    /// Plugin keys with a build currently running (duplicate triggers).
    building: HashSet<String>,
    /// Plugins already warned about missing sources (log once per plugin).
    warned: HashSet<String>,
    build_tx: Sender<BuildOutcome>,
    build_rx: Receiver<BuildOutcome>,
    swap_tx: Sender<SwapDone>,
    swap_rx: Receiver<SwapDone>,
}

impl Default for HotReloadManager {
    fn default() -> Self {
        Self::new()
    }
}

impl HotReloadManager {
    pub fn new() -> Self {
        let (events_tx, events_rx) = unbounded();
        let (build_tx, build_rx) = unbounded();
        let (swap_tx, swap_rx) = unbounded();
        Self {
            enabled: true,
            watcher: None,
            events_tx,
            events_rx,
            watched: HashMap::new(),
            root_counts: HashMap::new(),
            pending: HashMap::new(),
            building: HashSet::new(),
            warned: HashSet::new(),
            build_tx,
            build_rx,
            swap_tx,
            swap_rx,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The effective config of a watched plugin, or the defaults.
    pub fn config_for(&self, key: &str) -> HotReloadConfig {
        self.watched
            .get(key)
            .map(|w| w.config.clone())
            .unwrap_or_default()
    }

    pub fn mark_building(&mut self, key: &str) {
        self.building.insert(key.to_string());
    }

    /// Clears a plugin's in-flight marker once its build finished.
    pub fn build_finished(&mut self, key: &str) {
        self.building.remove(key);
    }

    /// Receives a finished build outcome, if any.
    pub fn build_result(&self) -> Option<BuildOutcome> {
        self.build_rx.try_recv().ok()
    }

    /// Receives a finished unload/install step, if any.
    pub fn swap_result(&self) -> Option<SwapDone> {
        self.swap_rx.try_recv().ok()
    }

    /// The channel builds report on.
    pub fn build_tx(&self) -> Sender<BuildOutcome> {
        self.build_tx.clone()
    }

    /// The channel swap steps report on.
    pub fn swap_tx(&self) -> Sender<SwapDone> {
        self.swap_tx.clone()
    }

    /// Adds/removes watches so every loaded plugin is covered. Cheap when
    /// nothing changed: new plugins are watched, unloaded ones unwatched.
    pub fn sync(&mut self, loaded: &[LoadedPlugin]) {
        if !self.enabled {
            if !self.watched.is_empty() {
                let removed: Vec<Watched> = self.watched.drain().map(|(_, w)| w).collect();
                for w in removed {
                    for root in &w.roots {
                        self.remove_root(root);
                    }
                }
                tracing::debug!("Hot reload: disabled, all watchers cleared");
            }
            return;
        }
        if self.ensure_watcher().is_none() {
            return;
        }
        for plugin in loaded {
            if self.watched.contains_key(&plugin.key) {
                continue;
            }
            let config = hot_reload_config_for(&plugin.path);
            if !config.enabled {
                continue;
            }
            match watch_roots_for(plugin, &config) {
                Some((roots, filter_names)) => {
                    for root in &roots {
                        self.add_root(root.clone(), !plugin.is_python);
                    }
                    self.warned.remove(&plugin.key);
                    self.watched.insert(
                        plugin.key.clone(),
                        Watched {
                            is_python: plugin.is_python,
                            explicit_watch: config.watch_paths.is_some(),
                            config,
                            roots,
                            filter_names,
                        },
                    );
                }
                None => {
                    if self.warned.insert(plugin.key.clone()) {
                        tracing::warn!(
                            plugin = %plugin.name,
                            path = %plugin.path.display(),
                            "Hot reload: source crate not found, this plugin is not watched"
                        );
                    }
                }
            }
        }
        let stale: Vec<String> = self
            .watched
            .keys()
            .filter(|key| !loaded.iter().any(|p| &p.key == *key))
            .cloned()
            .collect();
        for key in stale {
            if let Some(w) = self.watched.remove(&key) {
                for root in &w.roots {
                    self.remove_root(root);
                }
            }
        }
    }

    /// Drains watcher events, applies the debounce and returns the plugins
    /// whose change window elapsed. Events for plugins that are already
    /// rebuilding are kept, so the newest state is picked up afterwards.
    pub fn take_ready(&mut self) -> Vec<Trigger> {
        while let Ok(path) = self.events_rx.try_recv() {
            if let Some(key) = self.match_event(&path) {
                self.pending.entry(path).or_insert((key, Instant::now()));
            }
        }
        let now = Instant::now();
        let mut triggers = Vec::new();
        let mut keep = HashMap::new();
        for (path, (key, at)) in self.pending.drain() {
            let Some(w) = self.watched.get(&key) else { continue };
            if now.duration_since(at) < w.config.debounce {
                keep.insert(path, (key, at));
                continue;
            }
            if self.building.contains(&key) {
                keep.insert(path, (key, Instant::now()));
                continue;
            }
            if !triggers.contains(&key) {
                self.building.insert(key.clone());
                triggers.push(key);
            }
        }
        self.pending = keep;
        triggers.into_iter().map(|key| Trigger { key }).collect()
    }

    /// Maps a watcher event path to the plugin key it belongs to, if any.
    fn match_event(&self, path: &Path) -> Option<String> {
        let file_name = path.file_name().map(|f| f.to_string_lossy().to_lowercase())?;
        // Never react to our own staging temp files.
        if file_name.contains(".hotreload-") || file_name.ends_with(".tmp") {
            return None;
        }
        for (key, w) in &self.watched {
            // The containing root decides: ignore components are matched
            // relative to the root, not in the absolute path (a deployed
            // plugin legitimately lives under a `target` directory).
            let Some(relative) = w
                .roots
                .iter()
                .filter_map(|root| path.strip_prefix(root).ok())
                .find(|rel| !rel.as_os_str().is_empty())
            else {
                continue;
            };
            let ignored = w.config.ignore_paths.iter().any(|ig| {
                relative
                    .components()
                    .any(|c| c.as_os_str().to_string_lossy() == ig.as_str())
            });
            if ignored {
                continue;
            }
            let matched = if w.explicit_watch {
                true
            } else if w.is_python {
                w.filter_names.contains(&file_name)
            } else {
                matches!(
                    path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
                    Some("rs") | Some("toml")
                )
            };
            if matched {
                return Some(key.clone());
            }
        }
        None
    }

    /// Creates the shared watcher once, wiring its events into our channel.
    fn ensure_watcher(&mut self) -> Option<&mut RecommendedWatcher> {
        if self.watcher.is_none() {
            let tx = self.events_tx.clone();
            let result = RecommendedWatcher::new(
                move |event: Result<notify::Event, notify::Error>| {
                    let Ok(event) = event else { return };
                    let relevant = matches!(
                        event.kind,
                        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                    );
                    if !relevant {
                        return;
                    }
                    for path in event.paths {
                        let _ = tx.send(path);
                    }
                },
                notify::Config::default(),
            );
            match result {
                Ok(watcher) => self.watcher = Some(watcher),
                Err(e) => {
                    tracing::error!(error = %e, "Hot reload: could not create the file watcher");
                    return None;
                }
            }
        }
        self.watcher.as_mut()
    }

    fn add_root(&mut self, root: PathBuf, recursive: bool) {
        let count = self.root_counts.entry(root.clone()).or_insert(0);
        if *count == 0 {
            if let Some(watcher) = self.watcher.as_mut() {
                let mode = if recursive { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };
                if let Err(e) = watcher.watch(&root, mode) {
                    tracing::warn!(path = %root.display(), error = %e, "Hot reload: could not watch path");
                }
            }
        }
        *count += 1;
    }

    fn remove_root(&mut self, root: &Path) {
        if let Some(count) = self.root_counts.get_mut(root) {
            *count -= 1;
            if *count == 0 {
                self.root_counts.remove(root);
                if let Some(watcher) = self.watcher.as_mut() {
                    let _ = watcher.unwatch(root);
                }
            }
        }
    }
}

/// Decides what to watch for one plugin: the crate directory (Rust,
/// recursive) or the script's folder (Python). Also returns the exact file
/// names a Python plugin reacts to.
fn watch_roots_for(
    plugin: &LoadedPlugin,
    config: &HotReloadConfig,
) -> Option<(Vec<PathBuf>, Vec<String>)> {
    if plugin.is_python {
        let parent = plugin.path.parent()?;
        if let Some(paths) = &config.watch_paths {
            let roots = paths
                .iter()
                .map(|p| parent.join(p))
                .filter(|p| p.exists())
                .collect();
            return Some((roots, Vec::new()));
        }
        let mut filter_names =
            vec![plugin.path.file_name()?.to_string_lossy().to_lowercase()];
        if let Some(manifest) = manifest_path_for(&plugin.path) {
            if let Some(name) = manifest.file_name() {
                filter_names.push(name.to_string_lossy().to_lowercase());
            }
        }
        return Some((vec![parent.to_path_buf()], filter_names));
    }
    let crate_dir = crate_dir_for(&plugin.path, &plugin.name)?;
    let roots = match &config.watch_paths {
        Some(paths) => paths
            .iter()
            .map(|p| crate_dir.join(p))
            .filter(|p| p.exists())
            .collect(),
        None => vec![crate_dir],
    };
    Some((roots, Vec::new()))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn config_defaults_when_the_section_is_missing() {
        let dir = std::env::temp_dir().join(format!("kroner_hr_cfg_{}", std::process::id()));
        let plugin = dir.join("plugins").join("demo.dll");
        write(&dir.join("plugins").join("demo.plugin.toml"), "name = \"demo\"\n");
        let config = hot_reload_config_for(&plugin);
        assert!(config.enabled);
        assert_eq!(config.debounce, Duration::from_millis(DEFAULT_DEBOUNCE_MS));
        assert_eq!(config.cargo_args, vec!["--release".to_string()]);
        assert_eq!(config.ignore_paths, vec!["target".to_string(), ".git".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_section_is_honored() {
        let dir = std::env::temp_dir().join(format!("kroner_hr_cfg2_{}", std::process::id()));
        let plugin = dir.join("demo.py");
        write(
            &dir.join("demo.plugin.toml"),
            "[hot_reload]\nenabled = false\ndebounce_ms = 120\ncargo_args = [\"--debug\"]\nignore_paths = [\"build\"]\n",
        );
        let config = hot_reload_config_for(&plugin);
        assert!(!config.enabled);
        assert_eq!(config.debounce, Duration::from_millis(120));
        assert_eq!(config.cargo_args, vec!["--debug".to_string()]);
        assert_eq!(config.ignore_paths, vec!["build".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crate_dir_is_found_from_both_layouts() {
        let root = std::env::temp_dir().join(format!("kroner_hr_crate_{}", std::process::id()));
        write(&root.join("Cargo.toml"), "[workspace]\nmembers = [\"plugins/demo\"]\n");
        write(&root.join("plugins").join("demo").join("Cargo.toml"), "[package]\nname = \"demo\"\n");

        // Source layout: the manifest lives inside the crate.
        let source_plugin = root.join("plugins").join("demo").join("demo.dll");
        write(&root.join("plugins").join("demo").join("plugin.toml"), "name = \"demo\"\n");
        assert_eq!(
            crate_dir_for(&source_plugin, "demo").as_deref(),
            Some(root.join("plugins").join("demo").as_path())
        );

        // Deployed layout: the manifest sits next to the dll in target/.
        let deployed = root.join("target").join("debug").join("plugins").join("demo.dll");
        write(&root.join("target").join("debug").join("plugins").join("demo.plugin.toml"), "name = \"demo\"\n");
        assert_eq!(
            crate_dir_for(&deployed, "demo").as_deref(),
            Some(root.join("plugins").join("demo").as_path())
        );

        // Unknown crate name: no source found.
        assert_eq!(crate_dir_for(&deployed, "other"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tail_keeps_the_last_lines() {
        let text = "1\n2\n3\n4\n5\n";
        assert_eq!(tail(text, 2), "4\n5");
        assert_eq!(tail(text, 10), "1\n2\n3\n4\n5");
    }

    #[test]
    fn staging_and_cleanup_write_next_to_the_plugin() {
        let dir = std::env::temp_dir().join(format!("kroner_hr_stage_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plugin = dir.join("demo.dll");
        std::fs::write(&plugin, b"old").unwrap();
        let artifact = dir.join("built.dll");
        std::fs::write(&artifact, b"new").unwrap();

        let (staged_new, staged_old) = stage_reload_files(Some(&artifact), &plugin).unwrap();
        let staged_new = staged_new.unwrap();
        let staged_old = staged_old.unwrap();
        assert!(staged_new.file_name().unwrap().to_string_lossy().contains("hotreload-new"));
        assert!(staged_old.file_name().unwrap().to_string_lossy().contains("hotreload-old"));
        assert!(staged_new.is_file() && staged_old.is_file());

        install_staged(Some(&staged_new), &plugin).unwrap();
        assert_eq!(std::fs::read(&plugin).unwrap(), b"new");
        cleanup_temps(&plugin);
        assert!(!staged_old.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn python_plugins_have_nothing_to_stage() {
        let dir = std::env::temp_dir().join(format!("kroner_hr_pystage_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plugin = dir.join("demo.py");
        std::fs::write(&plugin, b"print('hi')").unwrap();
        let (staged_new, staged_old) = stage_reload_files(None, &plugin).unwrap();
        assert!(staged_new.is_none() && staged_old.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_events_map_to_the_right_plugin() {
        let mut manager = HotReloadManager::new();
        // Simulate watched entries without touching notify.
        let crate_dir = std::env::temp_dir().join(format!("kroner_hr_match_{}", std::process::id()));
        let plugin = crate_dir.join("demo.dll");
        manager.watched.insert(
            "demo".to_string(),
            Watched {
                is_python: false,
                explicit_watch: false,
                config: HotReloadConfig::default(),
                roots: vec![crate_dir.clone()],
                filter_names: Vec::new(),
            },
        );
        let src = crate_dir.join("src").join("lib.rs");
        assert_eq!(manager.match_event(&src).as_deref(), Some("demo"));
        // Ignored subtrees and non-source files do not trigger.
        let target_file = crate_dir.join("target").join("x.rs");
        assert_eq!(manager.match_event(&target_file), None);
        let readme = crate_dir.join("README.md");
        assert_eq!(manager.match_event(&readme), None);
        let manifest = crate_dir.join("plugin.toml");
        assert_eq!(manager.match_event(&manifest).as_deref(), Some("demo"));
        let _ = std::fs::remove_dir_all(&crate_dir);
    }
}
