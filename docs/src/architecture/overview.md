# Architektúra áttekintés

A `Kroner Host` **mikrokerneles** elvű: maga a főprogram (`host`) nem tartalmaz
üzleti logikát, kizárólag alapszolgáltatásokat nyújt.

## Alapszolgáltatások (a kernelben)

* **Dock rendszer** — `eframe`/`egui` + `egui_dock`: több panel egy ablakon
  belül, négy előre beállított munkaterülettel (`F1`–`F4`).
* **Központi Üzenetbusz** — topic-alapú pub/sub, valós idejű forgalom-
  statisztikával (EMA sebesség, Bus Graph vizualizáció).
* **Folyamatfigyelő** — minden betöltött plugin és regisztrált alfolyamat
  CPU/RAM/állapot-követése, Unload/Kill.
* **Hibrid frontend** — deklaratív `UiNode` UI-készlet vagy teljes
  **WebView2** (`wry`) gyerekablak.
* **Dokumentációs szerver** — Swagger UI a plugin API-hoz a
  `http://127.0.0.1:7741/docs/api` címen (lásd
  [OpenAPI / Swagger](../api-reference/openapi.md)).

## Folyamat-modell

```mermaid
flowchart TB
    subgraph HOST["Host Process (host.exe)"]
        UI["egui + egui_dock Workspace"]
        WV["WebView2 Child Windows (wry)"]
        BUS["Central Message Bus (Pub/Sub + EMA)"]
        PM["Process Registry (sysinfo + Kill)"]
        LOG["Non-blocking LogBridge (file + stdout + UI)"]
        DOCS["Docs Server (Swagger UI, 127.0.0.1:7741)"]
        UI <--> BUS
        UI <--> PM
        UI <--> WV
        DOCS --> LOG
    end

    subgraph RUST_PROC["Isolated Rust Plugin Process (plugin_runner.exe)"]
        RUNNER["Runner TCP Client + C-ABI Bridge"]
        DLL["Native Plugin (.dll / .so)"]
        RUNNER <-->|"HostApi vtable (C-ABI)"| DLL
    end

    subgraph PY_PROC["Isolated Python Plugin Process (python -u)"]
        PY["Standalone Python Plugin (.py)"]
    end

    BUS <-->|"localhost TCP (JSON lines + base64)"| RUNNER
    BUS <-->|"stdin / stdout (JSON lines)"| PY
    PM -.->|"PID tracking + Kill"| RUST_PROC
    PM -.->|"PID tracking + Kill"| PY_PROC
```

Egy plugin összeomlása vagy fagyása soha nem állítja le a főablakot: a Rust
pluginek külön `plugin_runner.exe` folyamatban, a Python pluginek külön
`python` folyamatban futnak.

## Kernel modulok

| Modul (`host/src/kernel/`) | Felelősség |
|---|---|
| `main.rs` | Bootstrap (75 sor): logging, panic hook, eframe indítás |
| `app.rs` | `HostApp`: dock, menük, WebView2 életciklus, watchdog |
| `bus.rs` | `MessageBus`: pub/sub, snapshot, EMA sebességátlagolás |
| `plugin_host.rs` | `PluginManager`: felderítés, runner/Python indítás, IPC |
| `permissions.rs` | Manifest olvasás, capability-k, deny-by-default |
| `hot_reload.rs` | Fájlfigyelés, build, staging/rollback |
| `services.rs` | `ServiceHub`: kernel snapshotok és kérések a buszon |
| `dock.rs` / `layout.rs` | Munkaterületek, `workspaces.bin` perzisztencia |
| `session.rs` | `plugins.session.json` autostart |
| `process.rs` | `ProcessRegistry`: sysinfo metrikák, kill |
| `logging.rs` | Háromirányú nem-blokkoló naplózás |
| `docs_server.rs` | Swagger UI + OpenAPI kiszolgálás |

## Alapelv: minden panel plugin

A korábban beépített 5 rendszerpanel a **plugin migráció** óta külön plugin
folyamatban él a `plugins/` mappában. A kernel a `services.rs` modulon
keresztül a buszon publikálja a snapshotokat (`log.line`,
`process.snapshot`, `plugin.registry`, `bus.snapshot`, `host.status`) és
kiszolgálja a kéréseket (`process.kill`, `plugin.load`, `plugin.unload`,
`plugin.refresh`). Részletek: [Üzenetbusz](message-bus.md).
