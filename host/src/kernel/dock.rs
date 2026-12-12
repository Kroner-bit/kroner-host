use eframe::egui;
use egui_dock::{DockState, Node, NodeIndex, SurfaceIndex};
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic counter so every tab instance gets a unique, stable egui Id.
/// egui_dock's default `TabViewer::id` derives the Id from the tab *title*,
/// which collides (and errors) as soon as two tabs share a title.
static NEXT_TAB_UID: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_tab_uid() -> u64 {
    NEXT_TAB_UID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TabContent {
    /// Native panel built by a plugin from the shared UI kit.
    PluginPanel { panel_id: String },
    WebView { panel_id: String, title: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct PanelTab {
    pub(crate) uid: u64,
    pub(crate) content: TabContent,
}

impl PanelTab {
    pub fn new(content: TabContent) -> Self {
        Self {
            uid: next_tab_uid(),
            content,
        }
    }
}

/// A named dock layout, switched with its function key (F1-F4).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Workspace {
    pub name: String,
    pub key: egui::Key,
    pub dock: DockState<PanelTab>,
}

/// Builds a layout: `left` tabs in the main leaf, `right` tabs in a leaf split
/// off on the right (omitted when `right` is empty).
pub fn workspace(name: &str, key: egui::Key, left: Vec<TabContent>, right: Vec<TabContent>) -> Workspace {
    let mut dock = DockState::new(left.into_iter().map(PanelTab::new).collect());
    if !right.is_empty() {
        dock.main_surface_mut().split_right(
            NodeIndex::root(),
            0.6,
            right.into_iter().map(PanelTab::new).collect(),
        );
    }
    Workspace {
        name: name.to_string(),
        key,
        dock,
    }
}

/// Adds a tab to the focused leaf of the main surface (or the first leaf),
/// leaving the active tab unchanged.
///
/// Fix: tree index traversal helyett node index keresés.
/// A `dock.focused_leaf()` vagy `dock.main_surface()[n].is_leaf()` index-elés
/// megoldja a crash-t, amit a traversal position indexelés okozott.
pub fn add_tab(dock: &mut DockState<PanelTab>, content: TabContent) {
    let tab = PanelTab::new(content);
    let main = SurfaceIndex::main();
    let target = match dock.focused_leaf() {
        Some((s, n)) if s == main => Some(n),
        _ => {
            // Look up the first leaf by node index. The tree's storage order
            // is not its traversal order, so a position from `iter()` is NOT
            // a valid NodeIndex (indexing with it crashed on startup).
            let tree = dock.main_surface();
            // Guard against empty tree (len == 0) to avoid index out of bounds.
            if tree.len() == 0 {
                None
            } else {
                (0..tree.len())
                    .map(NodeIndex)
                    .find(|&n| tree[n].is_leaf())
            }
        }
    };
    if let Some(n) = target {
        // Double-check the index is still valid (defensive).
        let tree = dock.main_surface();
        if n.0 < tree.len() {
            if let Node::Leaf { tabs, .. } = &mut dock.main_surface_mut()[n] {
                tabs.push(tab);
                return;
            }
        }
    }
    // Empty layout or no leaf found: there is no view to steal focus from.
    dock.main_surface_mut().push_to_first_leaf(tab);
}

/// The four default workspaces. All of them start empty: every panel is a
/// plugin now, and the plugins open their windows when they load (the host
/// autostarts the plugins found in the plugin folder on first run; after
/// that the saved session decides). A saved layout fills a workspace back
/// with its tabs.
pub fn default_workspaces() -> Vec<Workspace> {
    vec![
        workspace("Overview", egui::Key::F1, vec![], vec![]),
        workspace("Plugins", egui::Key::F2, vec![], vec![]),
        workspace("Bus", egui::Key::F3, vec![], vec![]),
        workspace("Logs", egui::Key::F4, vec![], vec![]),
    ]
}

#[cfg(test)]
mod workspace_tests {
    use super::*;

    #[test]
    fn add_tab_works_without_a_focused_leaf() {
        // A fresh layout has no focused leaf. add_tab used to index the tree
        // with a traversal position, which panicked here.
        let mut ws = default_workspaces();
        let panel = TabContent::PluginPanel {
            panel_id: "demo_panel".to_string(),
        };
        add_tab(&mut ws[0].dock, panel);
        assert_eq!(ws[0].dock.iter_all_tabs().count(), 1);
    }

    #[test]
    fn add_tab_works_on_a_restored_layout() {
        // The crash was seen after a restart: a restored layout also starts
        // with no focused leaf.
        let bytes = crate::kernel::layout::to_bytes(&default_workspaces(), 0).expect("serialise");
        let (mut ws, _) = crate::kernel::layout::apply_bytes(default_workspaces(), &bytes);
        let panel = TabContent::WebView {
            panel_id: "demo_browser".to_string(),
            title: "Demo Browser".to_string(),
        };
        add_tab(&mut ws[1].dock, panel);
        assert_eq!(ws[1].dock.iter_all_tabs().count(), 1);
    }
}
