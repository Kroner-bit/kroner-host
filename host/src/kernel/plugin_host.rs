use super::bus::{BusEvent, MessageBus};
use super::config;
use super::hot_reload::{self, HotReloadManager};
use super::permissions;
use super::process::ProcessRegistry;
use super::session::SessionPlugin;
use crossbeam_channel::{unbounded, Receiver, Sender};
use kroner_plugin_api::{
    decode_payload, encode_bus_request, encode_payload, next_request_id, Capability,
    PythonIpcMessage, RunnerMessage, UiNode,
};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{TcpListener, TcpStream};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// A plugin discovered in the fixed plugin folder.
#[derive(Debug, Clone)]
pub struct PluginEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_python: bool,
}

/// The one and only plugin folder the host uses: `plugins` next to the
/// running executable. Created on startup if missing.
pub fn plugin_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("plugins")
}

/// Lists every loadable plugin in the plugin folder (.dll/.so/.py).
pub fn available_plugins() -> Vec<PluginEntry> {
    let dir = plugin_dir();
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Some(entry) = entry_for(path) {
                out.push(entry);
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Describes a plugin file, or `None` if it is not a plugin.
pub fn entry_for(path: PathBuf) -> Option<PluginEntry> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let is_python = match ext.as_deref() {
        Some("dll") | Some("so") => false,
        Some("py") => true,
        _ => return None,
    };
    Some(PluginEntry {
        name: plugin_name(&path),
        path,
        is_python,
    })
}

/// Display name / owner id of a plugin: its file stem.
fn plugin_name(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// Lowercased path, the key for case-insensitive duplicate detection.
fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

#[derive(Debug, Clone)]
pub enum UiCommand {
    OpenWebview {
        owner: String,
        panel_id: String,
        title: String,
        url_or_html: String,
        is_html: bool,
    },
    /// Create or update a native panel rendered with the shared UI kit.
    RenderPanel {
        owner: String,
        panel_id: String,
        title: String,
        root: UiNode,
    },
    /// Close one panel (native or WebView) of `owner`.
    ClosePanel { owner: String, panel_id: String },
    /// Close every panel opened by `owner` (plugin unloaded or exited).
    ClosePluginPanels { owner: String },
    /// A plugin process exited on its own: forget it and close its panels.
    PluginExited { owner: String, pid: u32 },
    /// A plugin added an entry to the Window menu.
    MenuItem {
        owner: String,
        item_id: String,
        label: String,
        panel_id: Option<String>,
    },
}

/// Services shared by every plugin.
#[derive(Clone)]
pub struct HostContext {
    pub bus: MessageBus,
    pub processes: ProcessRegistry,
    pub ui_tx: Sender<UiCommand>,
}

/// A plugin currently running in the host.
#[derive(Debug, Clone)]
pub struct LoadedPlugin {
    /// Lowercased path, unique key for duplicate-load prevention.
    pub key: String,
    pub name: String,
    pub path: PathBuf,
    pub is_python: bool,
    /// Process id. Every plugin, Python or Rust, runs in its own process.
    pub pid: Option<u32>,
    /// Bus topics this Rust plugin subscribed to (shown in the plugin list).
    pub topics: Arc<Mutex<Vec<String>>>,
    /// Control channel to a Rust plugin's runner (used for shutdown).
    pub control: Option<Arc<Mutex<TcpStream>>>,
    /// Capabilities the plugin holds (from its `plugin.toml` manifest, or
    /// the saved session). Deny by default: an empty list grants nothing.
    pub capabilities: Vec<Capability>,
}

/// A saved autostart entry: plugin path plus the capabilities it was
/// granted when it was last loaded.
#[derive(Debug, Clone)]
pub struct AutostartEntry {
    pub path: PathBuf,
    pub capabilities: Vec<Capability>,
}

/// Result of a Rust plugin start, delivered back to the UI thread.
struct LoadDone {
    key: String,
    name: String,
    result: Result<LoadedPlugin, String>,
}

/// One hot reload cycle in progress. The state machine lives on the plugin
/// manager (UI thread); the slow steps (build, process wait, file swap) run
/// on background threads and report through the hot reload channels.
#[derive(Debug, Clone)]
struct ReloadJob {
    key: String,
    name: String,
    path: PathBuf,
    is_python: bool,
    /// Capabilities of the currently loaded instance, restored on reload so
    /// the plugin keeps exactly the permissions it had.
    saved_caps: Vec<Capability>,
    /// Staged new build (Rust only), installed after the old process exited.
    staged: Option<PathBuf>,
    /// Backup of the current plugin file, restored if the install fails.
    staged_old: Option<PathBuf>,
    pid: Option<u32>,
    started: Instant,
}

pub struct PluginManager {
    host: HostContext,
    pub loaded: Vec<LoadedPlugin>,
    /// Keys of plugins that are starting in the background.
    pending: Vec<String>,
    /// Paths (and capabilities) loaded this session. Saved by the host and
    /// reloaded at startup.
    autostart: Vec<AutostartEntry>,
    done_tx: Sender<LoadDone>,
    done_rx: Receiver<LoadDone>,
    /// File watcher, debounce buffer and build/swap channels (Phase 5).
    hot: HotReloadManager,
    /// Reload cycles in flight, keyed by plugin key.
    reloads: HashMap<String, ReloadJob>,
    /// Keys reloaded recently: their `LoadDone` reports "Reloaded" instead
    /// of the regular "loaded" status (used for the UI badge).
    recent_reloads: HashMap<String, String>,
}

impl PluginManager {
    pub fn new(bus: MessageBus, processes: ProcessRegistry, ui_tx: Sender<UiCommand>) -> Self {
        let (done_tx, done_rx) = unbounded();
        Self {
            host: HostContext {
                bus,
                processes,
                ui_tx,
            },
            loaded: Vec::new(),
            pending: Vec::new(),
            autostart: Vec::new(),
            done_tx,
            done_rx,
            hot: HotReloadManager::new(),
            reloads: HashMap::new(),
            recent_reloads: HashMap::new(),
        }
    }

    /// True if a plugin with this path is loaded.
    pub fn is_loaded(&self, path: &Path) -> bool {
        let key = path_key(path);
        self.loaded.iter().any(|p| p.key == key)
    }

    /// True while a plugin with this path is starting.
    pub fn is_pending(&self, path: &Path) -> bool {
        self.pending.contains(&path_key(path))
    }

    /// True while a hot reload build/reload cycle is running for this path.
    pub fn is_reloading(&self, path: &Path) -> bool {
        self.reloads.contains_key(&path_key(path))
    }

    /// Whether automatic hot reload is switched on (Plugin Manager toggle).
    pub fn auto_reload(&self) -> bool {
        self.hot.enabled()
    }

    /// Switches automatic hot reload on or off. Manual "Reload" requests
    /// keep working either way.
    pub fn set_auto_reload(&mut self, enabled: bool) {
        self.hot.set_enabled(enabled);
        tracing::info!(enabled, "Hot reload: auto reload toggled");
    }

    /// Requests a manual reload (Plugin Manager "Reload" button).
    pub fn request_reload(&mut self, path: &Path) -> Result<(), String> {
        let key = path_key(path);
        let Some(plugin) = self.loaded.iter().find(|p| p.key == key).cloned() else {
            return Err(format!("Plugin is not loaded: {}", path.display()));
        };
        self.trigger_reload(&plugin)
    }

    /// Paths to load again at the next start (the saved session).
    pub fn autostart_paths(&self) -> Vec<PathBuf> {
        self.autostart.iter().map(|e| e.path.clone()).collect()
    }

    /// The full saved session, capabilities included, for the session file.
    pub fn autostart_entries(&self) -> Vec<SessionPlugin> {
        self.autostart
            .iter()
            .map(|e| SessionPlugin {
                path: e.path.clone(),
                capabilities: e.capabilities.iter().map(|c| c.as_str().to_string()).collect(),
            })
            .collect()
    }

    /// Restores the saved session: these entries are offered to `autostart`.
    /// Unknown capability names are dropped, so they grant nothing.
    pub fn set_autostart(&mut self, entries: Vec<SessionPlugin>) {
        self.autostart = entries
            .into_iter()
            .map(|e| AutostartEntry {
                path: e.path,
                capabilities: e
                    .capabilities
                    .iter()
                    .filter_map(|s| Capability::from_name(s))
                    .collect(),
            })
            .collect();
    }

    /// Loads every saved plugin that is not running yet. Called once at
    /// startup. Capabilities come from the saved session when there are
    /// any, otherwise from the plugin's manifest. Returns the number of
    /// plugins that were started.
    pub fn autostart(&mut self) -> usize {
        let mut started = 0;
        for entry in self.autostart.clone() {
            let Some(pe) = entry_for(entry.path.clone()) else { continue };
            let saved = (!entry.capabilities.is_empty()).then_some(entry.capabilities.clone());
            match self.load_with(&pe, saved) {
                Ok(()) => started += 1,
                Err(e) => tracing::warn!(path = %pe.path.display(), error = %e, "Autostart skipped"),
            }
        }
        started
    }

    /// Remembers a plugin's path and capabilities for the next start.
    fn remember(&mut self, plugin: &LoadedPlugin) {
        let path = &plugin.path;
        let entry = self
            .autostart
            .iter_mut()
            .find(|e| path_key(&e.path) == path_key(path));
        match entry {
            Some(entry) => entry.capabilities = plugin.capabilities.clone(),
            None => self.autostart.push(AutostartEntry {
                path: path.to_path_buf(),
                capabilities: plugin.capabilities.clone(),
            }),
        }
    }

    /// Starts a plugin. Python plugins start immediately; Rust plugins start
    /// in the background and appear in `loaded` once `poll` reports them.
    /// Capabilities are parsed from the plugin's `plugin.toml` manifest.
    pub fn load(&mut self, entry: &PluginEntry) -> Result<(), String> {
        self.load_with(entry, None)
    }

    /// Like [`load`](Self::load), but with saved capabilities from the
    /// session taking precedence over the manifest (so a plugin restored
    /// from the session keeps exactly the permissions it had).
    fn load_with(
        &mut self,
        entry: &PluginEntry,
        saved: Option<Vec<Capability>>,
    ) -> Result<(), String> {
        let path = entry.path.to_string_lossy().into_owned();
        if entry.is_python {
            self.load_python_plugin_with(&path, saved)
        } else {
            self.start_rust_plugin_with(&path, saved)
        }
    }

    /// Applies finished background starts. Returns status messages for the UI.
    pub fn poll(&mut self) -> Vec<String> {
        let mut messages = Vec::new();
        while let Ok(done) = self.done_rx.try_recv() {
            self.pending.retain(|k| k != &done.key);
            match done.result {
                Ok(plugin) => {
                    self.remember(&plugin);
                    self.loaded.push(plugin.clone());
                    // A freshly reloaded plugin reports its own status.
                    let message = match self.recent_reloads.remove(&plugin.key) {
                        Some(_) => format!("Reloaded {}", plugin.name),
                        None => format!("Plugin '{}' loaded", plugin.name),
                    };
                    messages.push(message);
                }
                Err(e) => {
                    self.recent_reloads.remove(&done.key);
                    messages.push(format!("Error: {}: {e}", done.name));
                }
            }
        }
        messages
    }

    // -----------------------------------------------------------------------
    // Hot reload (Phase 5)
    // -----------------------------------------------------------------------

    /// Drives the hot reload state machine once per frame: applies debounced
    /// file changes, collects build outcomes and finishes reload cycles.
    /// Returns status messages for the UI.
    pub fn poll_hot_reload(&mut self) -> Vec<String> {
        let mut messages = Vec::new();
        self.hot.sync(&self.loaded);

        // 1. Debounced file changes -> start a build cycle.
        for trigger in self.hot.take_ready() {
            let Some(plugin) = self.loaded.iter().find(|p| p.key == trigger.key).cloned() else {
                continue;
            };
            match self.trigger_reload(&plugin) {
                Ok(()) => messages.push(format!("Reloading {}...", plugin.name)),
                Err(e) => {
                    self.hot.build_finished(&trigger.key);
                    tracing::warn!(plugin = %plugin.name, error = %e, "Hot reload: skipped");
                }
            }
        }

        // 2. Build outcomes: failure aborts before anything is unloaded
        //    (rollback); success stages the new file and unloads.
        while let Some(outcome) = self.hot.build_result() {
            self.hot.build_finished(&outcome.key);
            match outcome.result {
                Err(e) => {
                    self.reloads.remove(&outcome.key);
                    tracing::error!(
                        plugin = %outcome.name,
                        error = %e,
                        "Hot reload: build failed, keeping the running plugin"
                    );
                    messages.push(format!("Error: reload failed: {e}"));
                }
                Ok(artifact) => {
                    let Some(mut job) = self.reloads.remove(&outcome.key) else { continue };
                    match hot_reload::stage_reload_files(artifact.as_deref(), &job.path) {
                        Ok((staged_new, staged_old)) => {
                            job.staged = staged_new;
                            job.staged_old = staged_old;
                        }
                        Err(e) => {
                            tracing::error!(
                                plugin = %job.name,
                                error = %e,
                                "Hot reload: staging failed, keeping the running plugin"
                            );
                            messages.push(format!("Error: reload failed: {e}"));
                            continue;
                        }
                    }
                    match self.unload_for_reload(&job.path) {
                        Ok(()) => {
                            // The job stays registered until the swap outcome
                            // arrives, which finishes the cycle with a load.
                            self.reloads.insert(job.key.clone(), job.clone());
                            self.spawn_waiter(job);
                        }
                        Err(e) => {
                            tracing::error!(
                                plugin = %job.name,
                                error = %e,
                                "Hot reload: unload failed, keeping the running plugin"
                            );
                            messages.push(format!("Error: reload failed: {e}"));
                        }
                    }
                }
            }
        }

        // 3. The old process exited and the new file (if any) is installed.
        while let Some(done) = self.hot.swap_result() {
            let Some(job) = self.reloads.remove(&done.key) else { continue };
            match done.result {
                Err(e) => {
                    hot_reload::restore_backup(job.staged_old.as_deref(), &job.path);
                    hot_reload::cleanup_temps(&job.path);
                    tracing::error!(
                        plugin = %job.name,
                        error = %e,
                        "Hot reload: could not install the rebuilt plugin, restoring the previous build"
                    );
                    messages.push(format!("Error: reload failed: {e}"));
                    // The previous file is back in place: load it again so
                    // the plugin does not stay unloaded.
                    if let Some(entry) = entry_for(job.path.clone()) {
                        if let Err(e) = self.load_with(&entry, Some(job.saved_caps.clone())) {
                            tracing::error!(plugin = %job.name, error = %e, "Hot reload: could not restore the previous plugin");
                            messages.push(format!("Error: reload failed: {e}"));
                        }
                    }
                }
                Ok(()) => {
                    hot_reload::cleanup_temps(&job.path);
                    let Some(entry) = entry_for(job.path.clone()) else {
                        messages.push(format!(
                            "Error: reload failed: {} is not a plugin file",
                            job.path.display()
                        ));
                        continue;
                    };
                    match self.load_with(&entry, Some(job.saved_caps.clone())) {
                        Ok(()) => {
                            tracing::info!(
                                plugin = %job.name,
                                elapsed_ms = job.started.elapsed().as_millis() as u64,
                                "Hot reload: plugin reloaded"
                            );
                            if job.is_python {
                                messages.push(format!("Reloaded {}", job.name));
                            } else {
                                // Rust loads finish asynchronously; poll()
                                // turns their LoadDone into "Reloaded".
                                self.recent_reloads.insert(job.key.clone(), job.name.clone());
                            }
                        }
                        Err(e) => {
                            tracing::error!(
                                plugin = %job.name,
                                error = %e,
                                "Hot reload: could not load the rebuilt plugin"
                            );
                            messages.push(format!("Error: reload failed: {e}"));
                        }
                    }
                }
            }
        }
        messages
    }

    /// Starts a reload cycle for a loaded plugin: build first (a build
    /// failure never unloads anything), then unload -> install -> load.
    fn trigger_reload(&mut self, plugin: &LoadedPlugin) -> Result<(), String> {
        if self.reloads.contains_key(&plugin.key) {
            return Err("a reload is already in progress".to_string());
        }
        if self.is_pending(&plugin.path) {
            return Err("the plugin is still starting".to_string());
        }
        let job = ReloadJob {
            key: plugin.key.clone(),
            name: plugin.name.clone(),
            path: plugin.path.clone(),
            is_python: plugin.is_python,
            saved_caps: plugin.capabilities.clone(),
            staged: None,
            staged_old: None,
            pid: plugin.pid,
            started: Instant::now(),
        };
        let config = self.hot.config_for(&job.key);
        self.hot.mark_building(&job.key);
        self.spawn_build_thread(&job, config);
        self.reloads.insert(job.key.clone(), job);
        Ok(())
    }

    /// Runs the build (or syntax check) on a background thread.
    fn spawn_build_thread(&self, job: &ReloadJob, config: hot_reload::HotReloadConfig) {
        let build_tx = self.hot.build_tx();
        let (key, name, path, is_python) =
            (job.key.clone(), job.name.clone(), job.path.clone(), job.is_python);
        thread::spawn(move || {
            let result = if is_python {
                hot_reload::check_python(&path).map(|()| None)
            } else {
                hot_reload::build_rust(&path, &name, &config).map(Some)
            };
            let _ = build_tx.send(hot_reload::BuildOutcome { key, name, result });
        });
    }

    /// Waits for the previous plugin process to exit and installs the staged
    /// build, all on a background thread. The result comes back as a swap
    /// outcome the next `poll_hot_reload` picks up and turns into a load.
    fn spawn_waiter(&self, job: ReloadJob) {
        let processes = self.host.processes.clone();
        let swap_tx = self.hot.swap_tx();
        thread::spawn(move || {
            if let Some(pid) = job.pid {
                hot_reload::wait_process_gone(&processes, pid);
            }
            let result = hot_reload::install_staged(job.staged.as_deref(), &job.path);
            if result.is_ok() {
                if let Some(backup) = &job.staged_old {
                    let _ = std::fs::remove_file(backup);
                }
            }
            let _ = swap_tx.send(hot_reload::SwapDone { key: job.key.clone(), result });
        });
    }

    /// Unloads a plugin as part of a reload: subscriptions and the process
    /// are torn down, but the saved session entry is kept and the plugin's
    /// panels stay open. The reloaded plugin re-renders into the same panel
    /// ids, so its tabs keep their position and refresh their content.
    fn unload_for_reload(&mut self, path: &Path) -> Result<(), String> {
        let key = path_key(path);
        let pos = self
            .loaded
            .iter()
            .position(|p| p.key == key)
            .ok_or_else(|| format!("Plugin is not loaded: {}", path.display()))?;
        let plugin = self.loaded.remove(pos);

        self.host.bus.unsubscribe_owner(&plugin.name);
        self.stop_process(&plugin);
        tracing::info!(plugin = %plugin.name, "Hot reload: unloading the previous instance");
        Ok(())
    }

    fn start_rust_plugin_with(
        &mut self,
        path: &str,
        saved: Option<Vec<Capability>>,
    ) -> Result<(), String> {
        let path_buf = PathBuf::from(path);
        let key = path_key(&path_buf);
        if self.loaded.iter().any(|p| p.key == key) || self.pending.contains(&key) {
            tracing::warn!(path = %path, "Rust plugin: refused - already loaded or starting");
            return Err(format!("Plugin is already loaded: {path}"));
        }
        let name = plugin_name(&path_buf);
        let capabilities = resolve_capabilities(&path_buf, name.clone(), saved);
        tracing::info!(
            path = %path,
            capabilities = ?capability_names(&capabilities),
            "Rust plugin: starting in its own process"
        );
        self.pending.push(key.clone());

        let host = self.host.clone();
        let done_tx = self.done_tx.clone();
        thread::spawn(move || {
            let result = start_runner(host, name.clone(), path_buf, capabilities);
            let _ = done_tx.send(LoadDone { key, name, result });
        });
        Ok(())
    }

    /// Unloads a plugin by path. Rust plugins get a shutdown message and are
    /// force-killed if they do not exit; Python plugins are killed directly.
    /// Every panel the plugin opened is closed, and the plugin is removed
    /// from the saved session.
    pub fn unload_plugin(&mut self, path: &Path) -> Result<(), String> {
        let key = path_key(path);
        let pos = self
            .loaded
            .iter()
            .position(|p| p.key == key)
            .ok_or_else(|| format!("Plugin is not loaded: {}", path.display()))?;
        let plugin = self.loaded.remove(pos);
        self.autostart.retain(|e| path_key(&e.path) != key);
        // A manual unload cancels any hot reload cycle in flight.
        if self.reloads.remove(&key).is_some() {
            self.hot.build_finished(&key);
            hot_reload::cleanup_temps(path);
            tracing::info!(path = %path.display(), "Hot reload: pending reload cancelled by manual unload");
        }
        self.recent_reloads.remove(&key);

        self.host.bus.unsubscribe_owner(&plugin.name);
        self.stop_process(&plugin);
        let _ = self.host.ui_tx.send(UiCommand::ClosePluginPanels {
            owner: plugin.name.clone(),
        });
        Ok(())
    }

    /// Stops one plugin process: asks a runner to shut down, then kills it
    /// with its whole process tree if it is still alive shortly after. The
    /// kill-tree covers both the processes the plugin registered and the
    /// unregistered OS children it spawned (`taskkill /T` on Windows), so
    /// workers never outlive their plugin.
    fn stop_process(&self, plugin: &LoadedPlugin) {
        if let Some(control) = &plugin.control {
            let _ = send_to(control, &RunnerMessage::Shutdown);
        }
        let name = plugin.name.clone();
        if let Some(pid) = plugin.pid {
            tracing::info!(plugin = %plugin.name, pid = pid, "Plugin: stopping process");
            let processes = self.host.processes.clone();
            let grace = if plugin.is_python { 0 } else { 1500 };
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(grace));
                let still_alive = processes.list().iter().any(|p| p.pid == pid && p.status != "Exited");
                if still_alive {
                    processes.kill_tree(pid);
                }
                // Every process the plugin registered dies with it (even if
                // the plugin itself already exited on its own).
                processes.kill_children_of(&name, Some(pid));
            });
        } else {
            let processes = self.host.processes.clone();
            thread::spawn(move || {
                processes.kill_children_of(&name, None);
            });
        }
    }

    /// Stops every plugin because the host is exiting. The saved session is
    /// kept, so the plugins start again with the host.
    pub fn shutdown_all(&mut self) {
        let plugins = self.loaded.clone();
        for plugin in &plugins {
            self.host.bus.unsubscribe_owner(&plugin.name);
            if let Some(control) = &plugin.control {
                let _ = send_to(control, &RunnerMessage::Shutdown);
            }
        }
        // Give the runners a moment to run plugin_shutdown, then make sure
        // nothing outlives the host (the job object covers a hard crash).
        thread::sleep(Duration::from_millis(400));
        for plugin in &plugins {
            // Kill the registered workers first, then the plugin's own
            // process tree.
            self.host
                .processes
                .kill_children_of(&plugin.name, plugin.pid);
            if let Some(pid) = plugin.pid {
                self.host.processes.kill_tree(pid);
            }
        }
        self.loaded.clear();
    }

    /// Removes a plugin whose process exited on its own. Matching on the PID
    /// keeps a late exit notice from an unloaded instance from removing a
    /// freshly reloaded one. Returns true if something was removed.
    /// The plugin stays in the saved session.
    pub fn forget(&mut self, owner: &str, pid: u32) -> bool {
        let before = self.loaded.len();
        self.loaded
            .retain(|p| !(p.name == owner && p.pid == Some(pid)));
        let removed = self.loaded.len() != before;
        if removed {
            self.host.bus.unsubscribe_owner(owner);
            tracing::info!(plugin = %owner, pid = pid, "Plugin removed from loaded list (process exited)");
        }
        removed
    }

    fn load_python_plugin_with(
        &mut self,
        script_path: &str,
        saved: Option<Vec<Capability>>,
    ) -> Result<(), String> {
        let path_buf = PathBuf::from(script_path);
        let key = path_key(&path_buf);
        if self.loaded.iter().any(|p| p.key == key) {
            tracing::warn!(path = %script_path, "Python plugin: refused - already loaded");
            return Err(format!("Plugin is already loaded: {script_path}"));
        }
        let capabilities = resolve_capabilities(&path_buf, plugin_name(&path_buf), saved);
        tracing::info!(
            path = %script_path,
            capabilities = ?capability_names(&capabilities),
            "Python plugin: capabilities"
        );

        static PYTHON: OnceLock<Option<(String, Vec<String>)>> = OnceLock::new();
        let (program, prefix_args) = PYTHON.get_or_init(find_python_interpreter).clone().ok_or_else(|| {
            "No working Python interpreter found (python / py -3 / python3). \
             Install Python, or disable the Microsoft Store app execution alias for 'python'."
                .to_string()
        })?;

        tracing::info!(path = %script_path, interpreter = %program, args = ?prefix_args, "Python plugin: spawning process");
        let mut command = Command::new(&program);
        command
            .args(&prefix_args)
            .arg("-u")
            .arg(script_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        apply_env_filter(&mut command);
        no_window(&mut command);
        let mut child = command.spawn().map_err(|e| {
            tracing::error!(path = %script_path, error = %e, "Python plugin: failed to spawn python");
            format!("Failed to spawn python plugin: {e}")
        })?;
        kill_with_host(&child);

        let pid = child.id();
        let name = plugin_name(&path_buf);
        tracing::info!(path = %script_path, pid = pid, "Python plugin: process started");
        self.host
            .processes
            .register(pid, format!("Py: {name}"), "Host".to_string());
        let plugin = LoadedPlugin {
            key,
            name: name.clone(),
            path: path_buf.clone(),
            is_python: true,
            pid: Some(pid),
            topics: Arc::new(Mutex::new(Vec::new())),
            control: None,
            capabilities: capabilities.clone(),
        };
        self.loaded.push(plugin.clone());
        self.remember(&plugin);

        let stdout = child.stdout.take().ok_or("Missing stdout")?;
        let mut stdin = child.stdin.take().ok_or("Missing stdin")?;

        // Push the plugin's parsed config snapshot right after startup, but
        // only when the `config` capability is granted (deny by default: no
        // capability, no config data in the plugin process).
        if capabilities.contains(&Capability::Config) {
            if let Some(doc) = config::load_config(&path_buf, &name) {
                match serde_json::to_string(&PythonIpcMessage::Config { doc }) {
                    Ok(line) => {
                        if writeln!(stdin, "{line}").and_then(|_| stdin.flush()).is_err() {
                            tracing::warn!(path = %script_path, "Python plugin: config push failed (process probably exited)");
                        }
                    }
                    Err(e) => tracing::warn!(path = %script_path, error = %e, "Python plugin: config push serialisation failed"),
                }
            }
        }

        let (py_tx, py_rx) = unbounded::<BusEvent>();
        let host = self.host.clone();
        let plugin_caps = capabilities.clone();
        let plugin_name_for_checks = name.clone();

        // Writer thread: forwards subscribed bus events to Python stdin.
        thread::spawn(move || {
            for event in py_rx {
                let payload: serde_json::Value = serde_json::from_slice(&event.payload)
                    .unwrap_or_else(|_| {
                        serde_json::Value::String(String::from_utf8_lossy(&event.payload).into_owned())
                    });
                let msg = PythonIpcMessage::BusEvent {
                    sender: event.sender,
                    topic: event.topic,
                    payload,
                };
                if let Ok(line) = serde_json::to_string(&msg) {
                    if writeln!(stdin, "{line}").is_err() {
                        tracing::warn!(pid = pid, "Python plugin: stdin write failed (process probably exited), stopping event forwarding");
                        break;
                    }
                    let _ = stdin.flush();
                }
            }
        });

        // Reader thread: reads JSON commands from Python stdout.
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let Ok(msg) = serde_json::from_str::<PythonIpcMessage>(&line) else {
                    tracing::warn!(pid = pid, line = %line, "Python plugin: undecodable stdout line (expected one JSON object per line)");
                    continue;
                };
                // Deny by default: a command whose capability is not
                // granted is never executed.
                if let Some(cap) = permissions::required_capability_ipc(&msg) {
                    if !permissions::check(&plugin_name_for_checks, &plugin_caps, cap) {
                        continue;
                    }
                }
                let command = match msg {
                    PythonIpcMessage::BusPublish { topic, payload } => {
                        let bytes = serde_json::to_vec(&payload).unwrap_or_default();
                        host.bus.publish(name.clone(), topic, bytes);
                        None
                    }
                    PythonIpcMessage::BusSubscribe { topic } => {
                        host.bus.subscribe(name.clone(), topic, py_tx.clone());
                        None
                    }
                    PythonIpcMessage::BusRequest {
                        topic,
                        payload,
                        reply_topic,
                    } => {
                        // The host owns the envelope: wrap the payload into
                        // the bus request format and publish it on the
                        // request topic; the reply is a normal publish on
                        // reply_topic (the plugin subscribes to it itself).
                        let bytes = serde_json::to_vec(&payload).unwrap_or_default();
                        host.bus.publish(
                            name.clone(),
                            topic,
                            encode_bus_request(&reply_topic, &next_request_id(), &bytes),
                        );
                        None
                    }
                    PythonIpcMessage::RegisterProcess {
                        pid: sub_pid,
                        name: proc_name,
                        metadata,
                    } => {
                        host.processes
                            .register_with_meta(sub_pid, proc_name, name.clone(), metadata);
                        None
                    }
                    PythonIpcMessage::UnregisterProcess { pid: sub_pid } => {
                        host.processes.unregister(sub_pid);
                        None
                    }
                    PythonIpcMessage::OpenWebview {
                        panel_id,
                        title,
                        url_or_html,
                        is_html,
                    } => Some(UiCommand::OpenWebview {
                        owner: name.clone(),
                        panel_id,
                        title,
                        url_or_html,
                        is_html,
                    }),
                    PythonIpcMessage::UiRender {
                        panel_id,
                        title,
                        root,
                    } => Some(UiCommand::RenderPanel {
                        owner: name.clone(),
                        panel_id,
                        title,
                        root,
                    }),
                    PythonIpcMessage::ClosePanel { panel_id } => Some(UiCommand::ClosePanel {
                        owner: name.clone(),
                        panel_id,
                    }),
                    PythonIpcMessage::MenuItem {
                        item_id,
                        label,
                        panel_id,
                    } => Some(UiCommand::MenuItem {
                        owner: name.clone(),
                        item_id,
                        label,
                        panel_id: (!panel_id.is_empty()).then_some(panel_id),
                    }),
                    PythonIpcMessage::UiText { panel_id, text } => Some(UiCommand::RenderPanel {
                        owner: name.clone(),
                        title: panel_id.clone(),
                        panel_id,
                        root: UiNode::code(text),
                    }),
                    // Host -> plugin direction (the config push); the reader
                    // never produces it.
                    PythonIpcMessage::BusEvent { .. } => None,
                    PythonIpcMessage::Config { .. } => None,
                };
                if let Some(command) = command {
                    let _ = host.ui_tx.send(command);
                }
            }
            let exit_status = child.wait();
            tracing::info!(pid = pid, status = ?exit_status, "Python plugin: process exited");
            host.processes.unregister(pid);
            let _ = host.ui_tx.send(UiCommand::PluginExited {
                owner: name,
                pid,
            });
        });

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Process lifetime
// ---------------------------------------------------------------------------

/// Environment variables always passed through when the env whitelist is
/// active (the OS basics a child needs to run at all). Compared
/// case-insensitively.
const ENV_SAFE_LIST: &[&str] = &[
    "PATH", "PATHEXT", "SYSTEMDRIVE", "SYSTEMROOT", "WINDIR", "COMSPEC", "TEMP", "TMP",
    "HOMEDRIVE", "HOMEPATH", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "PROGRAMDATA",
    "PROGRAMFILES", "USERNAME", "COMPUTERNAME", "HOME", "LANG", "TZ",
];

/// The env whitelist for spawned plugin processes, configured with the
/// `KRONER_ENV_ALLOW_PREFIX` host environment variable (comma-separated
/// prefixes, e.g. `"KRONER_,SYSTEM_DRIVEN_TEMPLATES"`). Unset or empty means
/// "inherit everything" (the historical, backward-compatible behaviour).
fn env_allow_prefix() -> Option<Vec<String>> {
    let raw = std::env::var("KRONER_ENV_ALLOW_PREFIX").ok()?;
    let prefixes: Vec<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    if prefixes.is_empty() {
        None
    } else {
        Some(prefixes)
    }
}

/// Filters `vars` down to the safe-listed names plus every name starting
/// with one of the allowed prefixes (case-insensitive). `None` when no
/// whitelist is configured: the caller then simply inherits the full
/// environment.
fn filter_child_env(
    allow: Option<&[String]>,
    vars: &[(String, String)],
) -> Option<Vec<(String, String)>> {
    let allow = allow?;
    let allowed_name = |name: &str| {
        let upper = name.to_ascii_uppercase();
        ENV_SAFE_LIST.iter().any(|s| *s == upper)
            || allow
                .iter()
                .any(|p| upper.starts_with(&p.to_ascii_uppercase()))
    };
    Some(
        vars.iter()
            .filter(|(name, _)| allowed_name(name))
            .cloned()
            .collect(),
    )
}

/// Applies the env whitelist to a process the host is about to spawn. When
/// `KRONER_ENV_ALLOW_PREFIX` is set, the child only inherits the
/// safe-listed variables plus everything matching an allowed prefix - a
/// leaked secret in the host env (or an unrelated tool's variables) never
/// reaches plugin processes or, through them, their workers.
pub(crate) fn apply_env_filter(command: &mut Command) {
    let allow = env_allow_prefix();
    let Some(filtered) = filter_child_env(allow.as_deref(), &std::env::vars().collect::<Vec<_>>())
    else {
        return;
    };
    tracing::info!(
        passed = filtered.len(),
        dropped = std::env::vars().count() - filtered.len(),
        "Spawn env: whitelist active (KRONER_ENV_ALLOW_PREFIX)"
    );
    command.env_clear();
    command.envs(filtered);
}

/// On Windows, puts a child process into the host's job object so it cannot
/// outlive the host, even if the host crashes.
#[cfg(windows)]
fn kill_with_host(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject,
        JobObjectExtendedLimitInformation, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    };

    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            tracing::warn!("Could not create the plugin job object; plugins may outlive a crashing host");
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        ) == 0
        {
            tracing::warn!("Could not configure the plugin job object");
        }
        handle as usize
    });

    if job != 0 {
        let ok = unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _) };
        if ok == 0 {
            tracing::warn!(pid = child.id(), "Could not add plugin process to the job object");
        }
    }
}

#[cfg(not(windows))]
fn kill_with_host(_child: &Child) {}

/// Searches for a working Python interpreter. Plain `python` is often the
/// Microsoft Store stub on Windows, which exits with 9009 immediately, so
/// each candidate is probed by actually running it. Shared with the hot
/// reload build pipeline (see [`hot_reload::check_python`]).
pub(crate) fn find_python_interpreter() -> Option<(String, Vec<String>)> {
    let candidates: Vec<(String, Vec<String>)> = vec![
        ("python".to_string(), vec![]),
        ("py".to_string(), vec!["-3".to_string()]),
        ("python3".to_string(), vec![]),
    ];
    for (program, prefix) in candidates {
        let mut probe = Command::new(&program);
        probe.args(&prefix).arg("-c").arg("print('probe_ok')");
        no_window(&mut probe);
        if let Ok(output) = probe.output() {
            if output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("probe_ok")
            {
                tracing::info!(interpreter = %program, args = ?prefix, "Python plugin: interpreter found");
                return Some((program, prefix));
            }
        }
    }
    tracing::error!(
        "Python plugin: no working Python interpreter found (tried python, py -3, python3). \
         Install Python or fix the Microsoft Store app execution alias for 'python'."
    );
    None
}

// ---------------------------------------------------------------------------
// Rust plugins: one runner process per DLL
// ---------------------------------------------------------------------------

/// Locates `plugin_runner` next to the host executable.
fn find_runner() -> Result<PathBuf, String> {    let exe = if cfg!(windows) { "plugin_runner.exe" } else { "plugin_runner" };
    let path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(exe)))
        .ok_or("cannot locate the host directory")?;
    if path.exists() {
        Ok(path)
    } else {
        Err(format!(
            "{} not found - build the whole workspace (cargo build --workspace)",
            path.display()
        ))
    }
}

/// Keeps console windows from popping up when a helper process starts.
#[cfg(windows)]
pub(crate) fn no_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn no_window(_command: &mut Command) {}

/// Writes one protocol message to a runner. The lock is held only for the write.
fn send_to(control: &Arc<Mutex<TcpStream>>, msg: &RunnerMessage) -> std::io::Result<()> {
    let line = serde_json::to_string(msg).map_err(std::io::Error::other)?;
    let mut stream = control.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(stream, "{line}")?;
    stream.flush()
}

/// Forwards a plugin's console output to the log, line by line. Runs on its
/// own thread so a chatty plugin can never block the host.
fn forward_output<R: std::io::Read + Send + 'static>(name: String, pid: u32, pipe: R, stream: &'static str) {
    thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            tracing::info!(plugin = %name, pid = pid, stream = stream, "plugin output: {line}");
        }
    });
}

/// Decides a plugin's capabilities. **The manifest wins** (deny by default
/// stays intact: a manifest never grants more than it declares): when the
/// manifest grants a non-empty set, it overrides the saved session, so a
/// patched `plugin.toml` takes effect on the next load without an unload or
/// session reset. The saved session is only used when the plugin has no
/// manifest at all (e.g. a lost manifest) or grants nothing, so restoring a
/// session never grants a capability the manifest denies. Every decision is
/// logged.
fn resolve_capabilities(
    path: &Path,
    name: String,
    saved: Option<Vec<Capability>>,
) -> Vec<Capability> {
    let manifest = permissions::capabilities_for(path);
    match saved {
        // No manifest at all (lost or removed): fall back to the saved
        // session so the plugin does not silently lose its grants.
        Some(caps)
            if !caps.is_empty()
                && permissions::manifest_path_for(path).is_none() =>
        {
            tracing::warn!(
                plugin = %name,
                saved = ?capability_names(&caps),
                "Capabilities: no manifest found; using the saved session set"
            );
            caps
        }
        // Manifest present: it wins over the saved session (also when it
        // grants nothing - deny by default).
        Some(caps) if manifest != caps => {
            tracing::info!(
                plugin = %name,
                manifest = ?capability_names(&manifest),
                saved = ?capability_names(&caps),
                "Capabilities: the saved session differs from the manifest; using the manifest set"
            );
            manifest
        }
        Some(_) => manifest,
        None => manifest,
    }
}

/// Capability names for log lines.
fn capability_names(caps: &[Capability]) -> Vec<&'static str> {
    caps.iter().map(|c| c.as_str()).collect()
}

/// Starts a runner process, loads the DLL inside it and waits for `plugin_init`.
/// Runs on a background thread; never touches UI state.
fn start_runner(
    host: HostContext,
    name: String,
    path: PathBuf,
    capabilities: Vec<Capability>,
) -> Result<LoadedPlugin, String> {
    let runner = find_runner()?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("cannot open local port: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("listener setup failed: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("listener address unavailable: {e}"))?
        .port();

    let mut command = Command::new(&runner);
    command
        .arg(port.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_env_filter(&mut command);
    no_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("failed to start plugin runner: {e}"))?;
    kill_with_host(&child);
    let pid = child.id();
    if let Some(out) = child.stdout.take() {
        forward_output(name.clone(), pid, out, "stdout");
    }
    if let Some(err) = child.stderr.take() {
        forward_output(name.clone(), pid, err, "stderr");
    }

    // The runner connects back to us; give it a few seconds.
    let deadline = Instant::now() + Duration::from_secs(10);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    return Err("plugin runner did not connect in time".to_string());
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("connection to plugin runner failed: {e}"));
            }
        }
    };
    stream
        .set_nonblocking(false)
        .map_err(|e| format!("socket setup failed: {e}"))?;
    stream.set_nodelay(true).ok();
    let read_half = stream
        .try_clone()
        .map_err(|e| format!("socket clone failed: {e}"))?;
    let control = Arc::new(Mutex::new(stream));

    let topics = Arc::new(Mutex::new(Vec::new()));
    let (py_tx, py_rx) = unbounded::<BusEvent>();
    let (loaded_tx, loaded_rx) = unbounded::<i32>();

    // Bus events for this plugin are written to its runner by this thread.
    {
        let control = control.clone();
        let name = name.clone();
        thread::spawn(move || {
            for event in py_rx {
                let msg = RunnerMessage::BusEvent {
                    sender: event.sender,
                    topic: event.topic,
                    payload: encode_payload(&event.payload),
                };
                if send_to(&control, &msg).is_err() {
                    tracing::debug!(plugin = %name, "bus writer stopped (runner gone)");
                    break;
                }
            }
        });
    }

    {
        let host = host.clone();
        let name = name.clone();
        let topics = topics.clone();
        let caps = capabilities.clone();
        thread::spawn(move || runner_reader(host, name, pid, child, read_half, py_tx, loaded_tx, topics, caps));
    }

    send_to(
        &control,
        &RunnerMessage::Load {
            path: path.to_string_lossy().into_owned(),
            capabilities: capabilities.clone(),
            // The plugin's own config snapshot; `get_config` reads it in the
            // runner without a host round-trip. Only shipped when the
            // `config` capability is granted (deny by default).
            config: if capabilities.contains(&Capability::Config) {
                config::load_config(&path, &name).unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::Value::Null
            },
        },
    )
    .map_err(|e| format!("could not send load request: {e}"))?;

    let code = match loaded_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(code) => code,
        Err(_) => {
            host.processes.kill_process(pid);
            return Err("plugin did not finish loading (timeout)".to_string());
        }
    };
    if code != 0 {
        host.processes.kill_process(pid);
        return Err(format!("plugin_init returned error code {code}"));
    }

    host.processes
        .register(pid, format!("Rust: {name}"), "Host".to_string());
    tracing::info!(plugin = %name, pid = pid, "Rust plugin: loaded in its own process");

    Ok(LoadedPlugin {
        key: path_key(&path),
        name,
        path,
        is_python: false,
        pid: Some(pid),
        topics,
        control: Some(control),
        capabilities,
    })
}

/// Reads one runner's messages until the process exits, then reports the exit.
/// Every request the plugin sends is checked against its capabilities and
/// denied with an `EPERM` log line when the capability is missing.
#[allow(clippy::too_many_arguments)]
fn runner_reader(
    host: HostContext,
    name: String,
    pid: u32,
    mut child: Child,
    stream: TcpStream,
    bus_tx: Sender<BusEvent>,
    loaded_tx: Sender<i32>,
    topics: Arc<Mutex<Vec<String>>>,
    capabilities: Vec<Capability>,
) {
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<RunnerMessage>(&line) else {
            tracing::warn!(plugin = %name, line = %line, "Rust plugin: undecodable message from runner");
            continue;
        };
        // Deny by default: a request whose capability is not granted never
        // reaches the host services.
        if let Some(cap) = permissions::required_capability(&msg) {
            if !permissions::check(&name, &capabilities, cap) {
                continue;
            }
        }
        let command = match msg {
            RunnerMessage::Loaded { code } => {
                let _ = loaded_tx.send(code);
                None
            }
            RunnerMessage::Publish { topic, payload } => {
                host.bus.publish(name.clone(), topic, decode_payload(&payload));
                None
            }
            RunnerMessage::Subscribe { topic } => {
                topics.lock().unwrap_or_else(|e| e.into_inner()).push(topic.clone());
                host.bus.subscribe(name.clone(), topic, bus_tx.clone());
                None
            }
            RunnerMessage::BusRequest {
                topic,
                payload,
                reply_topic,
                request_id,
            } => {
                // The host owns the envelope format: wrap the raw payload
                // and publish it on the request topic. The reply is a normal
                // publish on reply_topic (the plugin subscribes to it
                // itself), so no synchronous round-trip is needed.
                host.bus.publish(
                    name.clone(),
                    topic,
                    encode_bus_request(&reply_topic, &request_id, &decode_payload(&payload)),
                );
                None
            }
            RunnerMessage::RegisterProcess {
                pid: sub_pid,
                name: proc_name,
                metadata,
            } => {
                host.processes
                    .register_with_meta(sub_pid, proc_name, name.clone(), metadata);
                None
            }
            RunnerMessage::UnregisterProcess { pid: sub_pid } => {
                host.processes.unregister(sub_pid);
                None
            }
            RunnerMessage::OpenWebview {
                panel_id,
                title,
                url_or_html,
                is_html,
            } => Some(UiCommand::OpenWebview {
                owner: name.clone(),
                panel_id,
                title,
                url_or_html,
                is_html,
            }),
            RunnerMessage::RenderPanel {
                panel_id,
                title,
                root,
            } => Some(UiCommand::RenderPanel {
                owner: name.clone(),
                panel_id,
                title,
                root,
            }),
            RunnerMessage::ClosePanel { panel_id } => Some(UiCommand::ClosePanel {
                owner: name.clone(),
                panel_id,
            }),
            RunnerMessage::MenuItem {
                item_id,
                label,
                panel_id,
            } => Some(UiCommand::MenuItem {
                owner: name.clone(),
                item_id,
                label,
                panel_id: (!panel_id.is_empty()).then_some(panel_id),
            }),
            // Host-to-runner messages never arrive in this direction.
            RunnerMessage::Load { .. } | RunnerMessage::BusEvent { .. } | RunnerMessage::Shutdown => {
                None
            }
        };
        if let Some(command) = command {
            let _ = host.ui_tx.send(command);
        }
    }

    let exit_status = child.wait();
    tracing::info!(plugin = %name, pid = pid, status = ?exit_status, "Rust plugin: process exited");
    host.processes.unregister(pid);
    let _ = host.ui_tx.send(UiCommand::PluginExited {
        owner: name,
        pid,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kroner_plugin_api::Capability;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kroner_plugin_host_{tag}_{}", std::process::id()))
    }

    /// A plugin file with a manifest granting exactly `webview`.
    fn plugin_with_webview_manifest(tag: &str) -> (PathBuf, PathBuf) {
        let dir = temp_dir(tag);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join(format!("{tag}.plugin.toml"));
        std::fs::write(&manifest, "[capabilities]\nwebview = true\n").unwrap();
        let plugin = dir.join(format!("{tag}.dll"));
        std::fs::write(&plugin, b"not really a dll").unwrap();
        (plugin, dir)
    }

    #[test]
    fn manifest_wins_over_the_saved_session() {
        // Issue: a patched plugin.toml must take effect without an unload
        // or a session reset.
        let (plugin, dir) = plugin_with_webview_manifest("caps_manifest_wins");
        // The saved session grants a different (stale) set...
        let saved = vec![Capability::Config, Capability::MenuItem];
        let resolved = resolve_capabilities(&plugin, "demo".into(), Some(saved.clone()));
        // ...but the manifest set wins.
        assert_eq!(resolved, vec![Capability::WebView]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn manifest_deny_wins_over_saved_grants() {
        // A manifest that exists but grants nothing must not be overridden
        // by the session: deny by default stays intact.
        let dir = temp_dir("caps_manifest_deny");
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("deny.plugin.toml");
        std::fs::write(&manifest, "name = \"deny\"\n").unwrap();
        let plugin = dir.join("deny.dll");
        std::fs::write(&plugin, b"").unwrap();
        let resolved = resolve_capabilities(&plugin, "deny".into(), Some(vec![Capability::WebView]));
        assert!(resolved.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saved_session_is_used_only_without_a_manifest() {
        // Lost/removed manifest: the saved session keeps the plugin's
        // grants so it does not silently lose its permissions.
        let dir = temp_dir("caps_no_manifest");
        std::fs::create_dir_all(&dir).unwrap();
        let plugin = dir.join("lost.dll");
        std::fs::write(&plugin, b"").unwrap();
        let saved = vec![Capability::WebView];
        let resolved = resolve_capabilities(&plugin, "lost".into(), Some(saved.clone()));
        assert_eq!(resolved, saved);
        // Nothing saved and no manifest: deny by default.
        assert!(resolve_capabilities(&plugin, "lost".into(), None).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn env_whitelist_passes_safe_and_prefixed_names() {
        let allow = vec!["KRONER_".to_string(), "MY_PLUGIN_".to_string()];
        let vars = vec![
            ("PATH".to_string(), "C:/bin".to_string()),
            ("APPDATA".to_string(), "C:/appdata".to_string()),
            ("KRONER_DATA_DIR".to_string(), "data".to_string()),
            ("MY_PLUGIN_TOKEN".to_string(), "t".to_string()),
            ("GITHUB_TOKEN".to_string(), "secret".to_string()),
            ("kroner_python".to_string(), "py".to_string()),
        ];
        let filtered = filter_child_env(Some(&allow), &vars).unwrap();
        let names: Vec<&str> = filtered.iter().map(|(n, _)| n.as_str()).collect();
        // Safe-listed variables pass...
        assert!(names.contains(&"PATH"));
        assert!(names.contains(&"APPDATA"));
        // ...as do allowed prefixes (case-insensitive)...
        assert!(names.contains(&"KRONER_DATA_DIR"));
        assert!(names.contains(&"MY_PLUGIN_TOKEN"));
        assert!(names.contains(&"kroner_python"));
        // ...but everything else (including secrets) is dropped.
        assert!(!names.contains(&"GITHUB_TOKEN"));
    }

    #[test]
    fn no_whitelist_configured_means_full_inheritance() {
        let vars = vec![("GITHUB_TOKEN".to_string(), "secret".to_string())];
        assert!(filter_child_env(None, &vars).is_none());
        // An empty KRONER_ENV_ALLOW_PREFIX also means "no whitelist".
        let filtered = filter_child_env(Some(&[]), &vars);
        assert!(filtered.is_none() || filtered.unwrap().is_empty());
    }
}
