# kroner_ui_kit

Part of the **Kroner SDK** ([Kroner Host](https://github.com/Kroner-bit/kroner-host)) —
one theme and one set of egui components for a modular Rust host, used by the
host's **own panels and by plugin panels** alike, so every window in the app
looks and behaves the same.

The name is prefixed with `kroner_` because the generic `ui_kit` family is
crowded on crates.io.

## What's inside

- **`color` module** — the whole project palette (INFO, ACCENT, SUCCESS, …)
  plus dark-mode role aliases (`BG`, `PANEL`, `SURFACE_DARK`, `FG`, `LINE` …).
- **`apply_theme`** — installs the app-wide dark egui style: square corners,
  flat hairline borders, compact spacing, custom text styles.
- **`dock_style`** — matching `egui_dock` tab bar/body styling (behind the
  default `dock` feature).
- **Components** — `page_header`, `card`, `card_with_actions`, `text`,
  `paragraph`, `badge`, `type_chip`, `button`, `banner`, `empty_state`,
  `key_value`, `data_table` (striped, resizable, clipping columns), and
  `code_block`.
- **Plugin panel renderer** — `render_plugin_ui` draws a declarative
  [`kroner_plugin_api::UiNode`] tree and collects the resulting
  [`kroner_plugin_api::UiEvent`]s; `PanelState` keeps per-widget values so a
  re-render never wipes out what the user is typing.

## Installation

```toml
[dependencies]
kroner_ui_kit = "1.0.0"
```

## Usage

```rust
use kroner_ui_kit as ui_kit;
use kroner_ui_kit::color;

// once at startup, before building the UI:
ui_kit::apply_theme(ctx);

// panels:
ui_kit::page_header(ui, "Processes", "All plugin-spawned processes");
ui_kit::card(ui, Some("Actions"), |ui| {
    if ui_kit::button(ui, "Refresh", kroner_plugin_api::ButtonVariant::Primary).clicked() {
        // ...
    }
    ui_kit::badge(ui, "running", kroner_plugin_api::Tone::Success);
});

// data tables with resizable columns:
ui_kit::data_table(ui, "my_table",
    &[("PID", ui_kit::Col::Auto(60.0)), ("Name", ui_kit::Col::Fill)],
    rows.len(),
    |i, row| { /* row.col(|ui| ...) */ });
```

### Rendering plugin panels

```rust
use kroner_ui_kit::{render_plugin_ui, PanelState};

let mut state = PanelState::default();
let mut events = Vec::new();
render_plugin_ui(ui, "my_panel", &root_ui_node, &mut state, &mut events);
// events: UiEvent{widget_id, kind, value} -> publish on ui.event.my_panel
```

## Features

| Feature | Default | Effect |
|---------|---------|--------|
| `dock`  | on      | Adds `egui_dock` and enables `dock_style` |

## Crates in the SDK

| Crate | Purpose |
|-------|---------|
| [`kroner_plugin_api`](https://crates.io/crates/kroner_plugin_api) | Protocol, C-ABI, UI trees |
| [`kroner_ui_kit`](https://crates.io/crates/kroner_ui_kit) | Shared egui theme + components |
| [`kroner_plugin_runner`](https://crates.io/crates/kroner_plugin_runner) | Out-of-process plugin runner binary |

## License

MIT OR Apache-2.0
