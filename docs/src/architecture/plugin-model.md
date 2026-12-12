# Plugin-modell

A rendszerben két, egymástól teljesen független plugin-típus létezik. Közös
bennük a manifest fájl, a capability-rendszer és a busz kommunikáció.

## Rust plugin (C-ABI, DLL)

* `cdylib` típusú dinamikus könyvtár, amely exportálja a `plugin_init`
  (kötelező) és `plugin_shutdown` (opcionális) belépési pontokat.
* Nem a `host.exe` tölti be: minden Rust pluginhoz külön
  **`plugin_runner.exe`** folyamat indul, amely a `libloading`-gal tölti a
  DLL-t és továbbítja a `HostApi` vtable hívásokat a buszra.

**Életciklus:**

```mermaid
sequenceDiagram
    autonumber
    participant UI as Host UI
    participant PM as PluginManager
    participant PR as plugin_runner.exe
    participant DLL as Plugin (.dll)

    UI->>PM: load(path)
    PM->>PM: TcpListener::bind("127.0.0.1:0")
    PM->>PR: spawn plugin_runner <port>
    PR->>PM: TCP connect (10 s timeout)
    PM->>PR: RunnerMessage::Load { path, capabilities }
    PR->>DLL: libloading::Library::new(path)
    PR->>DLL: plugin_init(&HostApi)
    DLL-->>PR: return 0 (siker)
    PR->>PM: RunnerMessage::Loaded { code: 0 }
    PM->>UI: LoadedPlugin regisztrálása + PID

    Note over PM,DLL: Futás közben: BusEvent / Publish / RenderPanel / OpenWebview

    UI->>PM: unload(path)
    PM->>PM: Bus leiratkozás (unsubscribe_owner)
    PM->>PR: RunnerMessage::Shutdown
    PR->>DLL: plugin_shutdown() (ha exportálva van)
    PR-->>PM: process exit
    Note over PM: Ha 1500 ms után is él -> kill_process(pid)
```

Miért külön folyamat?

1. **Crash-védelem:** a DLL szegmentációs hibája csak a saját
   `plugin_runner.exe`-t dönti le.
2. **Valódi erőforrás-mérés:** minden plugin saját PID, CPU% és RAM értékkel
   jelenik meg a Processes panelben.
3. **Tiszta unload:** a DLL felszabadítása folyamatkilépéssel történik
   (Windows-on a betöltött DLL zárolva van).

## Python plugin (JSON IPC)

* Egy közönséges `.py` fájl a `plugins/` mappában, külső SDK csomag nélkül:
  standard `json`, `sys`, `threading` modulokkal működik.
* A host `python -u <script.py>` formában indítja (pufferelés nélküli
  `stdin`/`stdout`), és **két dedikált szállal** kommunikál:
  * egy író szál továbbítja a feliratkozott `bus_event` üzeneteket a
    Python `stdin`-jére;
  * egy olvasó szál soronként dolgozza fel a `stdout`-ra írt JSON parancsokat
    (`PythonIpcMessage`).
* Nem-JSON sorok `WARN` naplót kapnak; ha a Python folyamat magától kilép,
  a host automatikusan leiratkoztatja és bezárja a paneljeit.

## Al-pluginok (Rust → Python)

Egy Rust plugin működhet domain-motorként, és magán belül futtathat
izolált **Python al-plugineket**, amelyek *kizárólag* a Rust plugin saját
szűrt `sub_api`-ját látják — a fő `HostApi`-t soha.

1. A Rust plugin `std::process::Command`-dal indítja az al-plugint
   (`python -u strategy.py`).
2. Azonnal regisztrálja a PID-jét a hostnál
   (`register_process(sub_pid, name, parent_plugin)`), így a Processes
   táblában a saját nevével mint szülővel jelenik meg.
3. Minden műveletet a Rust plugin validál, mielőtt a fő buszra engedné.
4. `plugin_shutdown()`-nál leállítja a gyerekeket és `unregister_process`-t
   hív.

## Manifest (`plugin.toml`)

Minden plugin mellett áll a `plugin.toml`: `<név>.plugin.toml` (deployolt
DLL), `<név>/plugin.toml` vagy közös `plugin.toml` mappában.

* `[capabilities]` — a kért jogosultságok (**deny by default**, lásd
  [Biztonság](security.md)).
* `[hot_reload]` — automatikus újratöltés beállításai (lásd
  [Hot Reload](../plugin-development/hot-reload.md)).
* `name`, `version`, `description`, `author`, `license`, `[ui]`,
  `[dependencies]` — tájékoztató jellegű mezők.

A teljes séma JSON-Neutron formátumban: [`docs/plugin.toml.schema.json`](https://github.com/Kroner-bit/kroner-host/blob/main/docs/plugin.toml.schema.json).
