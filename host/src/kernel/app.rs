use super::bus::{MessageBus, HOST_SENDER};
use super::dock::{add_tab, default_workspaces, PanelTab, TabContent, Workspace};
use super::plugin_host::{available_plugins, plugin_dir, PluginEntry, PluginManager, UiCommand};
use super::process::ProcessRegistry;
use super::services::ServiceHub;
use super::{layout, session};
use crate::ui_kit::{self, color, PanelState};
use crossbeam_channel::{unbounded, Receiver};
use eframe::egui;
use egui_dock::{DockArea, DockState, Node, NodeIndex, SurfaceIndex, TabIndex, TabViewer};
use kroner_plugin_api::{ui_event_topic, UiEvent, UiNode};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use wry::{PageLoadEvent, Rect as WryRect, WebView, WebViewBuilder};

/// Incremented once per processed UI frame. The watchdog thread uses it to
/// detect main-thread stalls that happen inside the OS message loop, where
/// our own frame-time watchdog can never reach.
static UI_FRAME_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Content of a plugin-built panel.
struct PluginPanel {
    owner: String,
    title: String,
    root: UiNode,
}

pub struct HostApp {
    workspaces: Vec<Workspace>,
    active_ws: usize,
    /// Last layout written to disk, and when the layout was last checked.
    last_layout_bytes: Vec<u8>,
    last_layout_check: Instant,
    /// A menu, popup or tooltip was open in the last finished frame.
    overlay_open: bool,
    /// Open state and draft text of the "Rename workspace" dialog.
    rename_open: bool,
    rename_draft: String,
    /// Menu entries the plugins registered in the Window menu.
    plugin_menu_items: Vec<(String, kroner_plugin_api::MenuItem)>,
    /// Plugin paths last written to the session file.
    last_session_json: String,
    /// Window-menu entry clicked this frame, handled after the menu closes.
    pending_menu_click: Option<kroner_plugin_api::MenuItem>,
    dock_style: egui_dock::Style,
    bus: MessageBus,
    processes: ProcessRegistry,
    plugin_manager: PluginManager,
    services: ServiceHub,
    ui_rx: Receiver<UiCommand>,
    /// panel_id -> plugin panel content
    plugin_panels: HashMap<String, PluginPanel>,
    /// panel_id -> local widget state of the plugin panel
    panel_states: HashMap<String, PanelState>,
    /// Plugin panels whose tab the user closed: updates keep their content
    /// fresh but never re-open the tab (reopen from the Window menu).
    dismissed_panels: HashSet<String>,
    webviews: HashMap<String, WebView>,
    /// panel_id -> owning plugin name (for closing panels on unload)
    webview_owners: HashMap<String, String>,
    /// panel_id -> last known visibility state (to avoid redundant COM calls)
    webview_visible: HashMap<String, bool>,
    last_window_pos: Option<egui::Pos2>,
    /// Start of the previous update() call. The gap between two update()
    /// calls covers painting, SwapBuffers and OS message handling - the
    /// parts the in-update frame timer cannot see.
    last_update_start: Option<Instant>,
    pending_webviews: Vec<(String, String, String, bool)>,
    webview_rects: HashMap<String, [f64; 4]>,
    webview_bounds_last: HashMap<String, Instant>,
    window_had_focus: bool,
    available_plugins: Vec<PluginEntry>,
    status_msg: String,
    /// Last status text seen, and when it appeared. Status messages expire.
    status_seen: String,
    status_at: Instant,
}

impl HostApp {
    pub fn new(log_rx: Receiver<String>, dock_style: egui_dock::Style) -> Self {
        let bus = MessageBus::new();
        let processes = ProcessRegistry::new();
        let (ui_tx, ui_rx) = unbounded();
        let plugin_manager = PluginManager::new(bus.clone(), processes.clone(), ui_tx);
        let services = ServiceHub::new(bus.clone(), processes.clone(), log_rx);

        // Register the host itself in the process monitor
        processes.register(
            std::process::id(),
            "Host Kernel".to_string(),
            "System".to_string(),
        );

        // Refresh process metrics on a background thread. sysinfo's full
        // process refresh can take seconds on heavily loaded systems and must
        // never block the UI thread.
        {
            let processes = processes.clone();
            thread::spawn(move || loop {
                let metrics_ok = std::panic::catch_unwind(|| {
                    processes.refresh_metrics();
                });
                if metrics_ok.is_err() {
                    tracing::error!("Process metrics thread panicked, restarting loop");
                }
                thread::sleep(Duration::from_secs(1));
            });
        }


        // The fixed plugin folder lives next to the executable; create it
        // on first run and list whatever is inside.
        let (workspaces, active_ws) = layout::apply(default_workspaces());
        let _ = std::fs::create_dir_all(plugin_dir());
        let available_plugins = available_plugins();

        let mut app = Self {
            workspaces,
            active_ws,
            last_layout_bytes: Vec::new(),
            last_layout_check: Instant::now(),
            overlay_open: false,
            rename_open: false,
            rename_draft: String::new(),
            plugin_menu_items: Vec::new(),
            last_session_json: String::new(),
            pending_menu_click: None,
            dock_style,
            bus,
            processes,
            plugin_manager,
            services,
            ui_rx,
            plugin_panels: HashMap::new(),
            panel_states: HashMap::new(),
            dismissed_panels: HashSet::new(),
            webviews: HashMap::new(),
            webview_owners: HashMap::new(),
            webview_visible: HashMap::new(),
            last_window_pos: None,
            last_update_start: None,
            pending_webviews: Vec::new(),
            webview_rects: HashMap::new(),
            webview_bounds_last: HashMap::new(),
            window_had_focus: true,
            available_plugins,
            status_msg: String::new(),
            status_seen: String::new(),
            status_at: Instant::now(),
        };

        // Plugins loaded last time start again with the host. On the very
        // first run (no saved session yet) every plugin found in the plugin
        // folder is started, so a fresh install boots with its panels.
        let first_run = !session::session_path().exists();
        let saved = session::load_default();
        if first_run {
            let available = app.available_plugins.clone();
            tracing::info!(
                count = available.len(),
                "First run: starting every plugin found in the plugin folder"
            );
            for entry in &available {
                let _ = app.plugin_manager.load(entry);
            }
        } else if !saved.is_empty() {
            app.plugin_manager.set_autostart(saved);
            let started = app.plugin_manager.autostart();
            tracing::info!(started = started, "Plugin session restored");
        }
        app
    }

    /// Writes the layouts and the plugin session to disk when they changed.
    fn save_layouts(&mut self) {
        let Some(bytes) = layout::to_bytes(&self.workspaces, self.active_ws) else {
            return;
        };
        if bytes != self.last_layout_bytes {
            match std::fs::write(layout::layout_path(), &bytes) {
                Ok(()) => self.last_layout_bytes = bytes,
                Err(e) => tracing::warn!(error = %e, "Could not save workspace layouts"),
            }
        }

        // Plugins loaded this session (and their capabilities), for the
        // next start.
        let entries = self.plugin_manager.autostart_entries();
        if let Ok(json) = serde_json::to_string(&entries) {
            if json != self.last_session_json {
                session::save(&session::session_path(), &entries);
                self.last_session_json = json;
            }
        }
    }

    /// Finds a tab by content across ALL workspaces: returns the workspace
    /// index with the surface, node and tab location inside it.
    fn find_tab_by<F: Fn(&TabContent) -> bool>(
        &self,
        pred: F,
    ) -> Option<(usize, SurfaceIndex, NodeIndex, TabIndex)> {
        for (wi, ws) in self.workspaces.iter().enumerate() {
            for (si, surface) in ws.dock.iter_surfaces().enumerate() {
                for (ni, node) in surface.iter_nodes().enumerate() {
                    if let Node::Leaf { tabs, .. } = node {
                        for (ti, tab) in tabs.iter().enumerate() {
                            if pred(&tab.content) {
                                return Some((wi, SurfaceIndex(si), NodeIndex(ni), TabIndex(ti)));
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn dock(&self) -> &DockState<PanelTab> {
        &self.workspaces[self.active_ws].dock
    }

    fn dock_mut(&mut self) -> &mut DockState<PanelTab> {
        &mut self.workspaces[self.active_ws].dock
    }

    /// Makes `ws` the visible workspace.
    fn switch_workspace(&mut self, ws: usize) {
        if ws != self.active_ws && ws < self.workspaces.len() {
            self.active_ws = ws;
            tracing::info!(workspace = %self.workspaces[ws].name, "UI: workspace switched");
        }
    }

    /// Adds a tab WITHOUT activating or focusing it: background activity must
    /// never switch the view the user is looking at. The tab goes to the
    /// active workspace.
    fn add_tab_in_background(&mut self, content: TabContent) {
        add_tab(self.dock_mut(), content);
    }

    /// Ensures a tab exists somewhere (any workspace), never focusing it.
    fn ensure_tab(&mut self, content: TabContent, pred: impl Fn(&TabContent) -> bool) {
        if self.find_tab_by(pred).is_none() {
            self.add_tab_in_background(content);
        }
    }

    /// Explicit user request (Window menu): show the tab, switching to its
    /// workspace if needed, and focus it.
    fn open_or_focus(&mut self, content: TabContent) {
        let probe = content.clone();
        if self.find_tab_by(|c| c == &probe).is_none() {
            self.add_tab_in_background(content);
        }
        if let Some((ws, surface, node, tab)) = self.find_tab_by(|c| c == &probe) {
            self.active_ws = ws;
            let dock = self.dock_mut();
            dock.set_active_tab((surface, node, tab));
            dock.set_focused_node_and_surface((surface, node));
        }
    }
    /// Spawns the UI-thread watchdog. Every 2 seconds it checks whether the
    /// frame counter advanced; if not, it nudges the UI with a repaint request
    /// and checks again. Two consecutive misses (>= 4 s with no frames) means
    /// the main thread is blocked inside the OS message loop.
    pub fn spawn_ui_watchdog(ctx: egui::Context) {
        thread::spawn(move || {
            let mut last_seen = UI_FRAME_COUNTER.load(Ordering::Relaxed);
            loop {
                thread::sleep(Duration::from_secs(2));
                let current = UI_FRAME_COUNTER.load(Ordering::Relaxed);
                if current != last_seen {
                    last_seen = current;
                    continue;
                }
                ctx.request_repaint();
                thread::sleep(Duration::from_secs(2));
                let current = UI_FRAME_COUNTER.load(Ordering::Relaxed);
                if current != last_seen {
                    last_seen = current;
                    tracing::debug!("Watchdog: UI was idle, repaint request unblocked it");
                    continue;
                }
                tracing::error!(
                    "Watchdog: UI THREAD STALLED for >=4s - no frames processed despite repaint requests. \
                     The block is inside the OS message loop / a native call, not in the Rust UI code."
                );
                last_seen = current;
            }
        });
    }

    fn drain_events(&mut self, frame: &eframe::Frame) {
        // The bus event log has no host-side panel anymore; the Message Bus
        // plugin reads traffic itself. The channel must still be drained or
        // it would grow without bound.
        while self.bus.ui_log_rx.try_recv().is_ok() {}

        while let Ok(cmd) = self.ui_rx.try_recv() {
            match cmd {
                UiCommand::RenderPanel {
                    owner,
                    panel_id,
                    title,
                    root,
                } => {
                    // Trace level: this fires on every plugin panel update,
                    // and a debug line here would feed the log viewer panel
                    // on every render.
                    tracing::trace!(owner = %owner, panel_id = %panel_id, "UI: RenderPanel command");
                    let is_new = !self.plugin_panels.contains_key(&panel_id);
                    self.plugin_panels.insert(
                        panel_id.clone(),
                        PluginPanel { owner, title, root },
                    );
                    if is_new {
                        self.dismissed_panels.remove(&panel_id);
                    }
                    if !self.dismissed_panels.contains(&panel_id) {
                        let pid = panel_id.clone();
                        self.ensure_tab(TabContent::PluginPanel { panel_id }, move |c| {
                            matches!(c, TabContent::PluginPanel { panel_id } if panel_id == &pid)
                        });
                    }
                }
                UiCommand::OpenWebview {
                    owner,
                    panel_id,
                    title,
                    url_or_html,
                    is_html,
                } => {
                    tracing::info!(
                        panel_id = %panel_id,
                        title = %title,
                        owner = %owner,
                        kind = if is_html { "html" } else { "url" },
                        "UI: OpenWebview command"
                    );
                    self.webview_owners.insert(panel_id.clone(), owner);
                    let pid = panel_id.clone();
                    self.ensure_tab(
                        TabContent::WebView {
                            panel_id: panel_id.clone(),
                            title: title.clone(),
                        },
                        move |c| matches!(c, TabContent::WebView { panel_id, .. } if panel_id == &pid),
                    );
                    // Only create the underlying WebView once per panel_id;
                    // reopening an existing tab must reuse the live instance.
                    if !self.webviews.contains_key(&panel_id) {
                        self.pending_webviews
                            .push((panel_id, title, url_or_html, is_html));
                    }
                }
                UiCommand::ClosePanel { owner, panel_id } => {
                    tracing::info!(owner = %owner, panel_id = %panel_id, "UI: ClosePanel command");
                    self.close_panels(&owner, Some(&panel_id));
                }
                UiCommand::ClosePluginPanels { owner } => {
                    tracing::info!(owner = %owner, "UI: ClosePluginPanels command");
                    self.close_panels(&owner, None);
                }
                UiCommand::PluginExited { owner, pid } => {
                    self.plugin_menu_items.retain(|(o, _)| o != &owner);
                    if self.plugin_manager.forget(&owner, pid) {
                        self.close_panels(&owner, None);
                    }
                }
                UiCommand::MenuItem {
                    owner,
                    item_id,
                    label,
                    panel_id,
                } => {
                    tracing::info!(owner = %owner, item = %item_id, label = %label, "UI: plugin menu item registered");
                    let item = kroner_plugin_api::MenuItem {
                        item_id,
                        label,
                        panel_id,
                    };
                    // One entry per (plugin, item id): a restarted plugin replaces its old one.
                    self.plugin_menu_items.retain(|(o, i)| !(o == &owner && i.item_id == item.item_id));
                    self.plugin_menu_items.push((owner, item));
                }
            }
        }

        // Create any pending WebView2 child windows
        for (panel_id, _title, url_or_html, is_html) in self.pending_webviews.drain(..) {
            let builder = if is_html {
                WebViewBuilder::new().with_html(url_or_html)
            } else {
                WebViewBuilder::new().with_url(url_or_html)
            };
            let panel_for_log = panel_id.clone();
            let builder = builder.with_on_page_load_handler(move |ev, url| {
                let kind = match ev {
                    PageLoadEvent::Started => "started",
                    PageLoadEvent::Finished => "finished",
                };
                tracing::info!(panel_id = %panel_for_log, kind = kind, url = %url, "WebView2 page load");
            });
            let panel_for_title = panel_id.clone();
            let builder = builder.with_document_title_changed_handler(move |title| {
                tracing::debug!(panel_id = %panel_for_title, title = %title, "WebView2 document title changed");
            });
            match builder.build_as_child(frame) {
                Ok(wv) => {
                    tracing::info!(panel_id = %panel_id, "UI: WebView2 panel created");
                    // Start hidden; visibility sync shows it only while its tab is active.
                    let _ = wv.set_visible(false);
                    self.webview_visible.insert(panel_id.clone(), false);
                    self.webviews.insert(panel_id, wv);
                }
                Err(e) => {
                    tracing::error!(panel_id = %panel_id, error = %e, "UI: failed to create WebView2 panel");
                }
            }
        }
    }

    /// Closes panels owned by `owner`: one panel if `only` is given, all of
    /// them otherwise. Covers plugin-built panels and WebViews.
    fn close_panels(&mut self, owner: &str, only: Option<&str>) {
        let matches_id = |id: &str| only.map_or(true, |o| o == id);
        let had_panels = self.plugin_panels.values().any(|p| p.owner == owner)
            || self.webview_owners.values().any(|o| o == owner);
        let plugin_ids: HashSet<String> = self
            .plugin_panels
            .iter()
            .filter(|(id, p)| p.owner == owner && matches_id(id))
            .map(|(id, _)| id.clone())
            .collect();
        let webview_ids: HashSet<String> = self
            .webview_owners
            .iter()
            .filter(|(id, o)| o.as_str() == owner && matches_id(id))
            .map(|(id, _)| id.clone())
            .collect();

        for ws in self.workspaces.iter_mut() {
            for (_, node) in ws.dock.iter_all_nodes_mut() {
                if let Node::Leaf { tabs, active, .. } = node {
                    let before = tabs.len();
                    tabs.retain(|t| match &t.content {
                        TabContent::PluginPanel { panel_id } => !plugin_ids.contains(panel_id),
                        TabContent::WebView { panel_id, .. } => !webview_ids.contains(panel_id),
                    });
                    if tabs.len() != before && active.0 >= tabs.len() {
                        *active = TabIndex(tabs.len().saturating_sub(1));
                    }
                }
            }
        }

        for id in &plugin_ids {
            self.plugin_panels.remove(id);
            self.panel_states.remove(id);
            self.dismissed_panels.remove(id);
        }
        // Closing everything of a plugin (unload, exit) drops its menu entries.
        if only.is_none() && had_panels {
            self.plugin_menu_items.retain(|(o, _)| o != owner);
        }
        for id in &webview_ids {
            if self.webviews.remove(id).is_some() {
                tracing::info!(owner = %owner, panel_id = %id, "UI: WebView2 closed");
            }
            self.webview_owners.remove(id);
            self.webview_rects.remove(id);
            self.webview_bounds_last.remove(id);
            self.webview_visible.remove(id);
        }
        tracing::info!(
            owner = %owner,
            plugin_panels = plugin_ids.len(),
            webviews = webview_ids.len(),
            "UI: panels closed"
        );
    }

    /// True while any egui menu, popup, dropdown or tooltip is open. Checked
    /// at the END of a frame, so it reflects what the frame opened.
    fn any_overlay_open(&self) -> bool {
        self.overlay_open
    }

    /// Remembers whether the frame that just finished left a menu open.
    /// egui draws menus, dropdowns and dialogs on the Foreground and Middle
    /// layers; tooltips (Tooltip order) are ignored so the WebView does not
    /// flicker when the pointer rests on a widget.
    fn note_overlay_state(&mut self, ctx: &egui::Context) {
        let is_overlay = |l: egui::LayerId| matches!(l.order, egui::Order::Foreground | egui::Order::Middle);
        let pointer_pos = ctx.input(|i| i.pointer.latest_pos());
        self.overlay_open = ctx.memory(|m| {
            m.areas().visible_layer_ids().iter().any(|l| is_overlay(*l))
                || pointer_pos.and_then(|p| m.layer_id_at(p)).is_some_and(is_overlay)
        });
    }

    /// Syncs WebView2 child-window visibility with tab visibility: a WebView
    /// is shown only while its tab is the active tab of its leaf, no floating
    /// dock window exists, no menu or dialog is open, and the main window is
    /// not being moved/resized. The WebView is a native child window and
    /// always draws ABOVE the egui surface, so it would cover any egui menu.
    fn sync_webview_visibility(&mut self, window_moving: bool) {
        // Only the active workspace can show webviews; the others are hidden.
        let dock = self.dock();
        let overlay_open = self.any_overlay_open();
        let any_window = dock
            .iter_surfaces()
            .any(|s| matches!(s, egui_dock::Surface::Window(_, _)));

        let mut visible_ids: HashSet<String> = HashSet::new();
        if !any_window && !window_moving && !overlay_open {
            for (_, node) in dock.iter_all_nodes() {
                if let Node::Leaf { tabs, active, .. } = node {
                    if let Some(tab) = tabs.get(active.0) {
                        if let TabContent::WebView { panel_id, .. } = &tab.content {
                            visible_ids.insert(panel_id.clone());
                        }
                    }
                }
            }
        }

        for (panel_id, wv) in self.webviews.iter() {
            let desired = visible_ids.contains(panel_id);
            let current = self.webview_visible.get(panel_id).copied().unwrap_or(true);
            if desired != current {
                let _ = wv.set_visible(desired);
                tracing::debug!(panel_id = %panel_id, visible = desired, "UI: WebView2 visibility changed");
                self.webview_visible.insert(panel_id.clone(), desired);
            }
        }
    }

    /// Housekeeping after the dock was drawn: drop WebViews whose tab was
    /// closed, and remember plugin panels the user closed.
    fn cleanup_closed_tabs(&mut self) {
        let mut open_webviews: HashSet<String> = HashSet::new();
        let mut open_panels: HashSet<String> = HashSet::new();
        for (_, tab) in self.workspaces.iter().flat_map(|ws| ws.dock.iter_all_tabs()) {
            match &tab.content {
                TabContent::WebView { panel_id, .. } => {
                    open_webviews.insert(panel_id.clone());
                }
                TabContent::PluginPanel { panel_id } => {
                    open_panels.insert(panel_id.clone());
                }
            }
        }
        self.webviews.retain(|id, _| {
            let keep = open_webviews.contains(id);
            if !keep {
                tracing::debug!(panel_id = %id, "UI: WebView2 instance dropped (tab closed)");
            }
            keep
        });
        self.webview_rects.retain(|id, _| open_webviews.contains(id));
        self.webview_bounds_last.retain(|id, _| open_webviews.contains(id));
        self.webview_visible.retain(|id, _| open_webviews.contains(id));

        for id in self.plugin_panels.keys() {
            if !open_panels.contains(id) && self.dismissed_panels.insert(id.clone()) {
                tracing::debug!(panel_id = %id, "UI: plugin panel closed by user (kept, reopen from Window menu)");
            }
        }
    }

    /// Publishes collected plugin-panel interactions on the bus.
    fn publish_ui_events(&mut self, events: Vec<UiEvent>) {
        for ev in events {
            tracing::debug!(panel_id = %ev.panel_id, widget = %ev.widget_id, kind = %ev.kind, "UI: plugin panel event");
            if let Ok(payload) = serde_json::to_vec(&ev) {
                self.bus
                    .publish(HOST_SENDER.to_string(), ui_event_topic(&ev.panel_id), payload);
            }
        }
    }

    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_menu_bar")
            .frame(
                egui::Frame::none()
                    .fill(color::BG)
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    ui.label(egui::RichText::new("Kroner Host").strong().color(color::FG));
                    ui.add_space(12.0);
                    ui.menu_button("Workspace", |ui| {
                        ui.set_min_width(200.0);
                        let active = self.active_ws;
                        let mut chosen = None;
                        for (i, ws) in self.workspaces.iter().enumerate() {
                            let label = format!("F{}   {}", i + 1, ws.name);
                            if ui.selectable_label(i == active, label).clicked() {
                                chosen = Some(i);
                                ui.close_menu();
                            }
                        }
                        if let Some(i) = chosen {
                            self.switch_workspace(i);
                        }
                        ui.separator();
                        if ui.button("Rename current…").clicked() {
                            self.rename_draft = self.workspaces[self.active_ws].name.clone();
                            self.rename_open = true;
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Window", |ui| {
                        ui.set_min_width(200.0);
                        // Panels are plugins now: each registers its own entry
                        // here (plus every open plugin panel is listed below).
                        if !self.plugin_panels.is_empty() {
                            ui.separator();
                            ui.label(egui::RichText::new("Plugin panels").small().color(color::MUTED));
                            let mut panels: Vec<(String, String, String)> = self
                                .plugin_panels
                                .iter()
                                .map(|(id, p)| (id.clone(), p.title.clone(), p.owner.clone()))
                                .collect();
                            panels.sort();
                            for (id, title, owner) in panels {
                                if ui.button(format!("{title}  ·  {owner}")).clicked() {
                                    self.dismissed_panels.remove(&id);
                                    self.open_or_focus(TabContent::PluginPanel { panel_id: id });
                                    ui.close_menu();
                                }
                            }
                        }
                        // Entries the plugins registered themselves.
                        if !self.plugin_menu_items.is_empty() {
                            ui.separator();
                            ui.label(egui::RichText::new("Plugin menu").small().color(color::MUTED));
                            let mut items = self.plugin_menu_items.clone();
                            items.sort_by(|a, b| (&a.0, &a.1.label).cmp(&(&b.0, &b.1.label)));
                            for (owner, item) in items {
                                if ui.button(format!("{}  ·  {owner}", item.label)).clicked() {
                                    self.pending_menu_click = Some(item);
                                    ui.close_menu();
                                }
                            }
                        }
                    });
                });
            });
    }

    /// "Rename workspace" dialog. Enter or OK saves a non-empty name.
    fn rename_dialog(&mut self, ctx: &egui::Context) {
        if !self.rename_open {
            return;
        }
        let mut close = false;
        let mut save = false;
        let mut open = true;
        egui::Window::new("Rename workspace")
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.rename_draft)
                        .hint_text("Workspace name")
                        .margin(egui::Margin::symmetric(8.0, 5.0))
                        .desired_width(240.0),
                );
                if response.lost_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        save = true;
                    } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close = true;
                    }
                }
                if !response.has_focus() && !response.lost_focus() {
                    response.request_focus();
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let empty = self.rename_draft.trim().is_empty();
                    if ui.add_enabled(!empty, egui::Button::new("OK")).clicked() {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if !open {
            close = true;
        }
        if save && !close {
            let name = self.rename_draft.trim().to_string();
            if !name.is_empty() {
                tracing::info!(workspace = %name, "UI: workspace renamed");
                self.workspaces[self.active_ws].name = name;
            }
            close = true;
        }
        if close {
            self.rename_open = false;
        }
    }

    fn status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(color::BG)
                    .inner_margin(egui::Margin::symmetric(10.0, 4.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let muted = |t: String| egui::RichText::new(t).small().color(color::MUTED);
                    ui.label(muted(format!(
                        "F{} {}",
                        self.active_ws + 1,
                        self.workspaces[self.active_ws].name.as_str()
                    )));
                    ui.label(muted("·".into()));
                    ui.label(muted(format!("{} plugins loaded", self.plugin_manager.loaded.len())));
                    ui.label(muted("·".into()));
                    ui.label(muted(format!("{} processes", self.processes.list().len())));
                });
            });
    }
}

struct AppTabViewer<'a> {
    plugin_panels: &'a HashMap<String, PluginPanel>,
    panel_states: &'a mut HashMap<String, PanelState>,
    ui_events: &'a mut Vec<UiEvent>,
    webviews: &'a mut HashMap<String, WebView>,
    webview_rects: &'a mut HashMap<String, [f64; 4]>,
    webview_bounds_last: &'a mut HashMap<String, Instant>,
    pixels_per_point: f32,
}

impl<'a> TabViewer for AppTabViewer<'a> {
    type Tab = PanelTab;

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        match &tab.content {
            TabContent::PluginPanel { panel_id } => self
                .plugin_panels
                .get(panel_id)
                .map(|p| p.title.clone())
                .unwrap_or_else(|| panel_id.clone())
                .into(),
            TabContent::WebView { title, .. } => title.clone().into(),
        }
    }

    /// Unique egui Id per tab instance: two tabs with the same title
    /// (e.g. two panels of the same plugin) must never share an Id.
    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        egui::Id::new(("host_tab", tab.uid))
    }

    /// Native WebView2 child windows cannot be dragged out of the dock into
    /// floating window surfaces: they are positioned relative to the main window.
    fn allowed_in_windows(&self, tab: &mut Self::Tab) -> bool {
        !matches!(tab.content, TabContent::WebView { .. })
    }

    fn scroll_bars(&self, tab: &Self::Tab) -> [bool; 2] {
        match tab.content {
            // These manage their own scrolling / sizing.
            TabContent::WebView { .. } => [false, false],
            _ => [false, true],
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        // Scope every widget Id to this tab instance so duplicated tabs
        // can't collide.
        let uid = tab.uid;
        ui.push_id(uid, |ui| match &tab.content {
            TabContent::PluginPanel { panel_id } => self.show_plugin_panel(ui, panel_id),
            TabContent::WebView { panel_id, .. } => self.show_webview(ui, panel_id),
        });
    }
}

impl<'a> AppTabViewer<'a> {
    fn show_plugin_panel(&mut self, ui: &mut egui::Ui, panel_id: &str) {
        match self.plugin_panels.get(panel_id) {
            Some(panel) => {
                let state = self.panel_states.entry(panel_id.to_string()).or_default();
                ui_kit::render_plugin_ui(ui, panel_id, &panel.root, state, self.ui_events);
            }
            None => ui_kit::empty_state(ui, "Waiting for plugin…"),
        }
    }

    fn show_webview(&mut self, ui: &mut egui::Ui, panel_id: &str) {
        // A tab restored from the saved layout before its plugin started again.
        if !self.webviews.contains_key(panel_id) {
            ui_kit::empty_state(ui, "Waiting for plugin…");
            return;
        }
        let rect = ui.available_rect_before_wrap();
        let target = [
            rect.min.x as f64 * self.pixels_per_point as f64,
            rect.min.y as f64 * self.pixels_per_point as f64,
            rect.width().max(1.0) as f64 * self.pixels_per_point as f64,
            rect.height().max(1.0) as f64 * self.pixels_per_point as f64,
        ];

        // While any mouse button is held (tab drag, node resize), the layout
        // is transient - skip; the final layout is applied after release.
        if ui.input(|i| i.pointer.any_down()) {
            return;
        }
        if self.webview_rects.get(panel_id) == Some(&target) {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.webview_bounds_last.get(panel_id) {
            if now.duration_since(*last) < Duration::from_millis(100) {
                return;
            }
        }
        if let Some(wv) = self.webviews.get_mut(panel_id) {
            let _ = wv.set_bounds(WryRect {
                position: wry::dpi::PhysicalPosition::new(target[0], target[1]).into(),
                size: wry::dpi::PhysicalSize::new(target[2], target[3]).into(),
            });
            self.webview_rects.insert(panel_id.to_string(), target);
            self.webview_bounds_last.insert(panel_id.to_string(), now);
            tracing::trace!(panel_id = %panel_id, "UI: WebView2 bounds updated");
        }
    }
}

impl eframe::App for HostApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let frame_start = Instant::now();

        // A repaint is requested every 250 ms, so consecutive update() calls
        // should never be much further apart unless the window is minimized.
        // A larger gap means the main thread was stuck OUTSIDE update():
        // painting, SwapBuffers/vsync (GPU driver), or OS message handling.
        if let Some(prev) = self.last_update_start {
            let gap_ms = frame_start.duration_since(prev).as_millis() as u64;
            let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
            if gap_ms > 1000 && !minimized {
                tracing::warn!(
                    gap_ms = gap_ms,
                    focused = ctx.input(|i| i.focused),
                    "Frame gap - main thread was stuck outside update() (painting / SwapBuffers / GPU driver / OS messages)"
                );
            }
        }
        self.last_update_start = Some(frame_start);

        self.drain_events(frame);
        for message in self.plugin_manager.poll() {
            self.status_msg = message;
        }
        // Hot reload state machine: debounced file changes, builds, swaps.
        for message in self.plugin_manager.poll_hot_reload() {
            self.status_msg = message;
        }

        // Status messages ("Plugin loaded", errors) fade after a few seconds
        // instead of staying on screen until the next action.
        if self.status_msg != self.status_seen {
            self.status_seen = self.status_msg.clone();
            self.status_at = frame_start;
        }
        if !self.status_msg.is_empty() && frame_start.duration_since(self.status_at) > Duration::from_secs(4) {
            self.status_msg.clear();
            self.status_seen.clear();
        }

        // Host services: log feed, snapshots and plugin request topics.
        let status = self.status_msg.clone();
        self.services
            .run(&mut self.plugin_manager, &mut self.available_plugins, &status);

        let has_focus = ctx.input(|i| i.focused);
        if has_focus != self.window_had_focus {
            self.window_had_focus = has_focus;
            tracing::info!(focused = has_focus, "Window focus changed");
        }

        // F1-F4 switch workspaces.
        if let Some(ws) = ctx.input(|i| self.workspaces.iter().position(|w| i.key_pressed(w.key))) {
            self.switch_workspace(ws);
        }

        self.rename_dialog(ctx);
        self.menu_bar(ctx);

        // A plugin menu entry was clicked: focus its panel if it names one,
        // and tell the plugin (it may open or refresh its window).
        if let Some(item) = self.pending_menu_click.take() {
            tracing::info!(item = %item.item_id, "UI: plugin menu item clicked");
            if let Some(panel_id) = item.panel_id.clone() {
                self.dismissed_panels.remove(&panel_id);
                if self
                    .find_tab_by(|c| matches!(c, TabContent::PluginPanel { panel_id: p } if *p == panel_id))
                    .is_some()
                {
                    self.open_or_focus(TabContent::PluginPanel { panel_id });
                }
            }
            if let Some((owner, _)) = self
                .plugin_menu_items
                .iter()
                .find(|(_, i)| i.item_id == item.item_id)
                .cloned()
            {
                let event = kroner_plugin_api::MenuEvent {
                    owner,
                    item_id: item.item_id,
                };
                if let Ok(payload) = serde_json::to_vec(&event) {
                    self.bus
                        .publish(HOST_SENDER.to_string(), kroner_plugin_api::MENU_TOPIC.to_string(), payload);
                }
            }
        }
        self.status_bar(ctx);

        let mut ui_events: Vec<UiEvent> = Vec::new();
        let pixels_per_point = ctx.pixels_per_point();
        let mut viewer = AppTabViewer {
            plugin_panels: &self.plugin_panels,
            panel_states: &mut self.panel_states,
            ui_events: &mut ui_events,
            webviews: &mut self.webviews,
            webview_rects: &mut self.webview_rects,
            webview_bounds_last: &mut self.webview_bounds_last,
            pixels_per_point,
        };

        DockArea::new(&mut self.workspaces[self.active_ws].dock)
            .style(self.dock_style.clone())
            .show(ctx, &mut viewer);

        self.publish_ui_events(ui_events);
        self.cleanup_closed_tabs();

        // Detect OS window move/resize: the native webview children would
        // lag behind and flicker - hide them until the window is at rest.
        let outer_pos = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));
        let window_moving = match (outer_pos, self.last_window_pos) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        };
        self.last_window_pos = outer_pos;
        self.note_overlay_state(ctx);
        self.sync_webview_visibility(window_moving);

        let frame_ms = frame_start.elapsed().as_millis() as u64;
        let frame_no = UI_FRAME_COUNTER.fetch_add(1, Ordering::Relaxed);
        // Trace level only: the watchdog already reports real stalls, and this
        // line would otherwise flood the log at info level.
        if frame_no % 40 == 0 {
            tracing::trace!(frame = frame_no, "UI heartbeat");
        }
        if frame_ms > 150 {
            tracing::warn!(
                frame_ms = frame_ms,
                "Slow UI frame - the main thread was blocked this long"
            );
        }
        tracing::trace!(frame_ms = frame_ms, "UI frame finished");

        // Layouts are saved a few times per second at most, and only on change.
        if self.last_layout_check.elapsed() >= Duration::from_secs(2) {
            self.last_layout_check = Instant::now();
            self.save_layouts();
        }

        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_layouts();
        self.plugin_manager.shutdown_all();
    }
}
