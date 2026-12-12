# Konfiguráció

A hostnak **nincs** központi konfigurációs fájlja; a beállítások az
állapotfájlokban és a manifestekben élnek.

## Állapotfájlok (a `host.exe` mellett)

| Fájl | Tartalom | Reset hatása |
|---|---|---|
| `workspaces.bin` | dock elrendezés, munkaterület-nevek (bincode) | törlés → alapértelmezett 4 munkaterület |
| `plugins.session.json` | betöltött pluginok útvonala + capability-k | törlés → első indítás: minden plugin auto-load |
| `logs\kroner-host.log` | napló (append) | törlés biztonságos |

## Plugin manifest (`plugin.toml`)

A teljes, JSON Schema formátumú referencia:
[`docs/plugin.toml.schema.json`](https://github.com/Kroner-bit/kroner-host/blob/main/docs/plugin.toml.schema.json).

```toml
name = "bus_inspector"
version = "1.0.0"
description = "Message Bus panel"
author = "Kroner Team"
license = "MIT"

[capabilities]
bus_publish = ["*"]
bus_subscribe = ["*", "ui.event.bus_inspector_panel"]
webview = true
menu_item = true
# ... többi: alapeset false / []

[ui]
default_workspace = "Bus"     # tájékoztató
default_panel = "Message Bus"

[dependencies]
plugin_api = "1.1"            # tájékoztató: elvárt protokoll verzió

[hot_reload]
enabled = true
debounce_ms = 500
cargo_args = ["--release"]
watch_paths = []
ignore_paths = ["target", ".git"]
```

* A `[capabilities]` és `[hot_reload]` a két géppel olvasott section;
  minden más mező tájékoztató.
* **Manifest helyei:** `<név>.plugin.toml` (deployolt DLL mellett),
  `<név>/plugin.toml`, vagy a plugin mappában közös `plugin.toml`.
* Ismeretlen kulcsok figyelmen kívül maradnak (előre kompatibilis).

## Environment

* `RUST_LOG` — lásd [Logolás](logging.md).
* `KRONER_DOCS_PORT` — Swagger UI port, default `7741`; foglalt portnál
  a host ephemeral portot választ.

## Hot reload tuning

* `debounce_ms` minimum `50`; nagy monorepónál `800–1000` csökkenti a
  zajos reloadokat.
* `watch_paths`-szal a figyelés leszűkíthető (pl. csak a plugin `src/`
  mappája); `ignore_paths` a `target/`, `.git/` kiszűrésére.
