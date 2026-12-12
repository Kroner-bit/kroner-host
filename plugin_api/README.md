# kroner_plugin_api

Part of the **Kroner SDK** ([Kroner Host](https://github.com/Kroner-bit/kroner-host)) — the
common protocol crate shared by every participant of a modular Rust host:

- **`HostApi`** — the C-ABI compatible struct a host hands to native Rust
  plugins on `plugin_init` (publish/subscribe, panels, processes, webviews).
- **`UiNode` / `UiEvent`** — declarative UI trees rendered by the host with the
  same components it uses for its own panels, plus the interaction events they
  produce.
- **`RunnerMessage`** — the JSON line protocol between the host and a
  [`kroner_plugin_runner`](https://crates.io/crates/kroner_plugin_runner)
  process.
- **`PythonIpcMessage`** — the stdin/stdout JSON protocol for standalone
  Python plugins.

The name is prefixed with `kroner_` because the generic `plugin_api` name is
already taken on crates.io.

## Installation

```toml
[dependencies]
kroner_plugin_api = "1.0.0"
```

## Writing a native Rust plugin

A plugin is a `cdylib` that exports the `plugin_init` entry point:

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib"]

[dependencies]
kroner_plugin_api = "1.0.0"
```

```rust
use kroner_plugin_api::{HostApi, MenuItem, MENU_TOPIC};

#[no_mangle]
pub unsafe extern "C" fn plugin_init(api: *const HostApi) -> i32 {
    let host = &*api;
    // Subscribe to a bus topic and render a panel via (host.register_panel)
    // are provided by the concrete host; this crate only defines the ABI and
    // the message formats both sides speak.
    0 // 0 = success
}

#[no_mangle]
pub unsafe extern "C" fn plugin_shutdown() {
    // called right before the library is unloaded
}
```

Every plugin receives its own `HostApi` instance: `host_ctx` identifies the
plugin, so every panel, subscription and process it creates is attributed to
it. A Rust plugin never shares a process with the host — it is loaded by
`kroner_plugin_runner` and talks to the host over localhost TCP using
`RunnerMessage` JSON lines.

## Declarative UI

Send a `UiNode` tree; the host renders it with its own widget set:

```json
{"type": "ui_render", "panel_id": "my_panel", "title": "My panel", "root": {
  "type": "column", "children": [
    {"type": "heading", "text": "Hello"},
    {"type": "button", "id": "go", "text": "Go", "variant": "primary"}
  ]
}}
```

Interactions arrive as `UiEvent`s on the `ui.event.<panel_id>` bus topic
(`ui_event_topic(panel_id)`), with `widget_id`, `kind` (`click`, `change`,
`submit`, `toggle`, `select`) and `value`.

## Python plugins

Standalone Python plugins speak `PythonIpcMessage` JSON lines over
stdin/stdout (`bus_publish`, `bus_subscribe`, `ui_text`, `open_webview`,
`register_process`, …) — the same shapes are defined here so host and plugin
stay in sync.

## Crates in the SDK

| Crate | Purpose |
|-------|---------|
| [`kroner_plugin_api`](https://crates.io/crates/kroner_plugin_api) | Protocol, C-ABI, UI trees |
| [`kroner_ui_kit`](https://crates.io/crates/kroner_ui_kit) | Shared egui theme + components |
| [`kroner_plugin_runner`](https://crates.io/crates/kroner_plugin_runner) | Out-of-process plugin runner binary |

## License

MIT OR Apache-2.0
