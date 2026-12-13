//! Building the panel's declarative [`UiNode`] tree from the plugin state.

use crate::state::{Row, State};
use kroner_plugin_api::{ButtonVariant, RichRow, TextStyle, UiNode};

pub const PANEL_ID: &str = "process_explorer_panel";
pub const PANEL_TITLE: &str = "Processes";

pub const W_FILTER: &str = "filter";
pub const W_KILL: &str = "kill";
pub const W_UNLOAD: &str = "unload";

/// Renders the whole panel (under the state lock).
pub fn render() {
    crate::state::with(|s| {
        let root = tree(s);
        kroner_plugin_api::support::render(PANEL_ID, PANEL_TITLE, &root);
    });
}

fn matches(s: &State, r: &Row) -> bool {
    let needle = s.filter.to_lowercase();
    needle.is_empty()
        || r.name.to_lowercase().contains(&needle)
        || r.parent.to_lowercase().contains(&needle)
        || r.label
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .contains(&needle)
        || r.group
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .contains(&needle)
}

fn tree(s: &State) -> UiNode {
    let rows: Vec<&Row> = s.rows.iter().filter(|r| matches(s, r)).collect();
    let count = rows.len();

    let table_rows = rows
        .iter()
        .map(|r| {
            let cpu = format!("{:.1}%", r.cpu);
            let mem = format!("{:.1} MB", r.mem_kb as f64 / 1024.0);
            let status = if r.status.contains("Run") {
                "Running".to_string()
            } else {
                r.status.clone()
            };
            let actions = match (r.action.as_str(), r.plugin_path.clone()) {
                ("unload", Some(_)) => vec![RichRow::action(W_UNLOAD, "Unload", ButtonVariant::Secondary)],
                ("kill", _) => vec![RichRow::action(W_KILL, "Kill", ButtonVariant::Danger)],
                _ => Vec::new(),
            };
            RichRow {
                cells: vec![
                    r.pid.to_string(),
                    r.name.clone(),
                    r.parent.clone(),
                    r.label.clone().unwrap_or_default(),
                    r.group.clone().unwrap_or_default(),
                    cpu,
                    mem,
                    status,
                ],
                actions,
                key: r.plugin_path.clone().unwrap_or_else(|| r.pid.to_string()).into(),
            }
        })
        .collect();

    let children = vec![
        UiNode::heading(PANEL_TITLE),
        UiNode::muted("Host process, plugin processes and in-process DLL modules"),
        UiNode::row(vec![
            UiNode::text_input(W_FILTER, s.filter.clone(), "Filter (name, parent, label, group)..."),
            UiNode::styled(
                format!("{count} of {} processes", s.rows.len()),
                TextStyle::Small,
            ),
        ]),
        UiNode::RichTable {
            columns: vec![
                "PID".to_string(),
                "NAME".to_string(),
                "PARENT".to_string(),
                "LABEL".to_string(),
                "GROUP".to_string(),
                "CPU".to_string(),
                "MEMORY".to_string(),
                "STATUS".to_string(),
            ],
            rows: table_rows,
        },
    ];
    UiNode::column(children)
}
