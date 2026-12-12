# kroner_plugin_runner

Part of the **Kroner SDK** ([Kroner Host](https://github.com/Kroner-bit/kroner-host)) —
the binary that runs **one native Rust plugin DLL in its own process**,
isolated from the host.

The host starts `plugin_runner <port>` and waits for it to connect on
localhost. The runner then serves the host's `Load` / `BusEvent` / `Shutdown`
messages and forwards the plugin's C API calls back to the host as
[`kroner_plugin_api::RunnerMessage`] JSON lines. A crash or hang in the plugin
therefore stops only this process, and every plugin gets its own real CPU and
memory numbers in the host's process monitor.

The crate name is prefixed with `kroner_` because the generic `plugin_runner`
family is crowded on crates.io; the installed **binary is still called
`plugin_runner`**.

## Installation

```sh
cargo install kroner_plugin_runner
```

Or add it to a workspace that builds the host, so `plugin_runner(.exe)` ends
up next to `host(.exe)`:

```toml
[dependencies]
kroner_plugin_runner = "1.0.0"
```

## Protocol

- Transport: one JSON object per line over a localhost TCP connection
  (`RunnerMessage` from `kroner_plugin_api`).
- The runner loads the plugin DLL with `libloading` and resolves
  `plugin_init` / `plugin_shutdown`.
- Bus callbacks from the host are forwarded into the plugin through the
  C-ABI callback registered at init; publish payloads are passed as raw bytes.

## Recommended build profile

For the smallest, fastest binary put this in your workspace root
(`Cargo.toml` of the workspace that builds the runner — profiles are only
honoured there):

```toml
[profile.release]
lto = "fat"
strip = true
codegen-units = 1
opt-level = 3
```

On Windows the build script (when the crate is built from its own checkout)
embeds `assets/icon.ico` if present and marks the executable as per-monitor
DPI-aware; both are best-effort and never break the build.

## Crates in the SDK

| Crate | Purpose |
|-------|---------|
| [`kroner_plugin_api`](https://crates.io/crates/kroner_plugin_api) | Protocol, C-ABI, UI trees |
| [`kroner_ui_kit`](https://crates.io/crates/kroner_ui_kit) | Shared egui theme + components |
| [`kroner_plugin_runner`](https://crates.io/crates/kroner_plugin_runner) | Out-of-process plugin runner binary |

## License

MIT OR Apache-2.0
