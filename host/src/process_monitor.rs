use kroner_plugin_api::ProcessMeta;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Debug, Clone)]
pub struct ManagedProcess {
    pub pid: u32,
    pub name: String,
    pub parent_plugin: String,
    /// Optional structured metadata from `register_process_meta`
    /// (free-form label, e.g. "run 42 - window 3").
    pub label: Option<String>,
    /// Optional grouping key from `register_process_meta`
    /// (e.g. the run id; filterable in the Process Monitor).
    pub group: Option<String>,
    pub cpu_usage: f32,
    pub memory_kb: u64,
    pub status: String,
}

#[derive(Clone)]
pub struct ProcessRegistry {
    processes: Arc<Mutex<HashMap<u32, ManagedProcess>>>,
    sys: Arc<Mutex<System>>,
}

impl ProcessRegistry {
    pub fn new() -> Self {
        Self {
            processes: Arc::new(Mutex::new(HashMap::new())),
            sys: Arc::new(Mutex::new(System::new_all())),
        }
    }

    pub fn register(&self, pid: u32, name: String, parent_plugin: String) {
        self.register_with_meta(pid, name, parent_plugin, None);
    }

    /// Registers a process with optional structured metadata
    /// (label / group) shown and filterable in the Process Monitor.
    pub fn register_with_meta(
        &self,
        pid: u32,
        name: String,
        parent_plugin: String,
        metadata: Option<ProcessMeta>,
    ) {
        tracing::info!(pid = pid, name = %name, parent = %parent_plugin, "Process: registered");
        let mut map = self.processes.lock().unwrap();
        map.insert(
            pid,
            ManagedProcess {
                pid,
                name,
                parent_plugin,
                label: metadata.as_ref().and_then(|m| m.label.clone()),
                group: metadata.as_ref().and_then(|m| m.group.clone()),
                cpu_usage: 0.0,
                memory_kb: 0,
                status: "Running".to_string(),
            },
        );
    }

    /// The registered processes belonging to `parent_plugin` (what the
    /// plugin itself registered through `register_process[_meta]`).
    pub fn children_of(&self, parent_plugin: &str) -> Vec<u32> {
        let map = self.processes.lock().unwrap();
        map.values()
            .filter(|p| p.parent_plugin == parent_plugin)
            .map(|p| p.pid)
            .collect()
    }

    pub fn unregister(&self, pid: u32) {
        if self.processes.lock().unwrap().remove(&pid).is_some() {
            tracing::info!(pid = pid, "Process: unregistered");
        } else {
            tracing::debug!(pid = pid, "Process: unregister called for unknown pid");
        }
    }

    pub fn refresh_metrics(&self) {
        let start = std::time::Instant::now();
        let mut sys = self.sys.lock().unwrap();
        sys.refresh_processes(ProcessesToUpdate::All, true);

        let mut map = self.processes.lock().unwrap();
        for (pid, entry) in map.iter_mut() {
            if let Some(proc_info) = sys.process(Pid::from_u32(*pid)) {
                entry.cpu_usage = proc_info.cpu_usage();
                entry.memory_kb = proc_info.memory() / 1024;
                entry.status = format!("{:?}", proc_info.status());
            } else {
                if entry.status != "Exited" {
                    tracing::info!(pid = *pid, name = %entry.name, "Process: detected exit (pid no longer alive)");
                }
                entry.status = "Exited".to_string();
            }
        }
        drop(map);
        drop(sys);
        let elapsed = start.elapsed();
        if elapsed.as_millis() > 300 {
            tracing::warn!(
                elapsed_ms = elapsed.as_millis() as u64,
                "Process metrics refresh was slow - possible system-level slowdown (AV scan, high load)"
            );
        }
        tracing::trace!(elapsed_ms = elapsed.as_millis() as u64, "Process metrics refreshed");
    }

    pub fn list(&self) -> Vec<ManagedProcess> {
        let map = self.processes.lock().unwrap();
        let mut list: Vec<_> = map.values().cloned().collect();
        list.sort_by_key(|p| p.pid);
        list
    }

    pub fn kill_process(&self, pid: u32) -> bool {
        tracing::info!(pid = pid, "Process: kill requested");
        self.kill_pid(pid)
    }

    /// Kills `pid` **and its whole OS process tree** (every child the
    /// process spawned, registered or not), then unregisters it. Used on
    /// plugin unload so worker/helper processes spawned by a plugin never
    /// outlive it.
    pub fn kill_tree(&self, pid: u32) -> bool {
        tracing::info!(pid = pid, "Process: kill tree requested");
        let killed = self.kill_tree_inner(pid);
        self.unregister(pid);
        killed
    }

    /// Kills every registered process of `parent_plugin` except `exclude`
    /// (typically the plugin's own PID, which the caller kills separately).
    /// Unregistered OS children are covered by [`kill_tree`] on the plugin's
    /// own PID.
    pub fn kill_children_of(&self, parent_plugin: &str, exclude: Option<u32>) -> usize {
        let children = self
            .children_of(parent_plugin)
            .into_iter()
            .filter(|pid| Some(*pid) != exclude)
            .collect::<Vec<_>>();
        let mut killed = 0;
        for pid in children {
            tracing::info!(pid = pid, parent = %parent_plugin, "Process: killing registered child (plugin stopping)");
            if self.kill_pid(pid) {
                killed += 1;
            }
            self.unregister(pid);
        }
        if killed > 0 {
            tracing::info!(
                parent = %parent_plugin,
                killed,
                "Process: registered child processes stopped with their plugin"
            );
        }
        killed
    }

    fn kill_pid(&self, pid: u32) -> bool {
        let mut sys = self.sys.lock().unwrap();
        // A process started a moment ago may not be in the periodic snapshot yet.
        sys.refresh_processes(ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true);
        if let Some(proc_info) = sys.process(Pid::from_u32(pid)) {
            let killed = proc_info.kill();
            if killed {
                tracing::info!(pid = pid, "Process: kill succeeded");
            } else {
                tracing::warn!(pid = pid, "Process: kill call returned false");
            }
            return killed;
        }
        tracing::warn!(pid = pid, "Process: kill requested but pid not found in system snapshot");
        false
    }

    /// Platform kill of `pid` plus every OS descendant.
    fn kill_tree_inner(&self, pid: u32) -> bool {
        #[cfg(windows)]
        {
            // taskkill /T walks the OS parent-child chain, so it also
            // reaches children the plugin never registered.
            if kill_tree_windows(pid) {
                return true;
            }
        }
        self.kill_pid(pid)
    }
}

/// Windows kill-tree via `taskkill /PID <pid> /T /F`.
#[cfg(windows)]
fn kill_tree_windows(pid: u32) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let result = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match result {
        Ok(status) if status.success() => {
            tracing::info!(pid = pid, "Process: OS process tree killed (taskkill /T)");
            true
        }
        Ok(status) => {
            tracing::debug!(pid = pid, code = ?status.code(), "Process: taskkill /T failed, falling back to the direct kill");
            false
        }
        Err(e) => {
            tracing::warn!(pid = pid, error = %e, "Process: could not run taskkill, falling back to the direct kill");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child process that lives long enough for the test to kill it.
    fn spawn_sleeper() -> u32 {
        #[cfg(windows)]
        let mut cmd = {
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = std::process::Command::new("sleep");
            c.arg("30");
            c
        };
        crate::kernel::plugin_host::no_window(&mut cmd);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        cmd.spawn().expect("test child process").id()
    }

    fn child_alive(pid: u32) -> bool {
        let mut sys = System::new();
        sys.refresh_processes(ProcessesToUpdate::Some(&[Pid::from_u32(pid)]), true);
        sys.process(Pid::from_u32(pid)).is_some()
    }

    #[test]
    fn kill_children_of_kills_only_its_own_children() {
        let registry = ProcessRegistry::new();
        let child_a = spawn_sleeper();
        let child_b = spawn_sleeper();
        registry.register(child_a, "worker A".into(), "plugin_a".into());
        registry.register(child_b, "worker B".into(), "plugin_b".into());

        assert_eq!(registry.children_of("plugin_a"), vec![child_a]);

        let killed = registry.kill_children_of("plugin_a", None);
        assert_eq!(killed, 1);
        // Small retry loop: the kill is asynchronous at the OS level.
        let mut gone = false;
        for _ in 0..50 {
            if !child_alive(child_a) {
                gone = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(gone, "child of plugin_a must be dead");
        // The other plugin's child survives, and it is no longer registered.
        assert!(registry.list().iter().all(|p| p.pid != child_a));
        assert!(registry.list().iter().any(|p| p.pid == child_b));
        assert!(child_alive(child_b), "child of plugin_b must survive");

        // Cleanup: also exercise kill_tree on the second child.
        registry.kill_tree(child_b);
        let mut gone_b = false;
        for _ in 0..50 {
            if !child_alive(child_b) {
                gone_b = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(gone_b, "kill_tree must stop the second child");
        assert!(registry.list().is_empty());
    }

    #[test]
    fn register_with_meta_stores_label_and_group() {
        let registry = ProcessRegistry::new();
        registry.register(4242, "plain".into(), "p".into());
        registry.register_with_meta(
            4243,
            "rich".into(),
            "p".into(),
            Some(ProcessMeta {
                label: Some("run 42 - window 3".into()),
                group: Some("run-42".into()),
            }),
        );
        let list = registry.list();
        let plain = list.iter().find(|p| p.pid == 4242).unwrap();
        assert!(plain.label.is_none() && plain.group.is_none());
        let rich = list.iter().find(|p| p.pid == 4243).unwrap();
        assert_eq!(rich.label.as_deref(), Some("run 42 - window 3"));
        assert_eq!(rich.group.as_deref(), Some("run-42"));
        registry.unregister(4242);
        registry.unregister(4243);
    }
}
