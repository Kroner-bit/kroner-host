<img src="assets/icon.svg" width="64" height="64" alt="">

# chart — Modular Rust Host

> Részletes, diagramokkal ellátott rendszer-, üzemeltetési és plugin-fejlesztői dokumentáció: **[DOCUMENTATION.md](DOCUMENTATION.md)**,
> és mdBook formátumban a **[docs/](docs/)** mappában (`mdbook build docs`,
> CI-ben GitHub Pages + PDF export).

Egy moduláris, plugin-alapú Rust alkalmazás. A fő program (`host`) egy egui/eframe
ablak dockolt panelekkel, amelybe különálló modulok (pluginek) tölthetők be:
Rust DLL-ek és Python szkriptek egyaránt.

![Képernyőkép a futó alkalmazásról: Bus Graph, Logs, Message Bus és Processes panelek](assets/screenshot.png)

## Felépítés

```
chart/
├── plugin_api/           # Közös ABI + IPC protokoll (Rust és Python pluginek is ezt használják)
├── ui_kit/               # Közös egui téma + komponensek (a host ÉS a plugin panelek rajzolásához)
├── plugin_runner/        # Folyamat-izolált futtató a Rust DLL plugineknek
├── host/                 # A kernel: dock, bus, plugin-kezelés, service-ök
│   └── src/
│       ├── main.rs             # Bootstrap (75 sor)
│       └── kernel/             # app, dock, bus, plugin_host, services, layout, session, logging
└── plugins/              # A beépített panelek pluginként (mindegyik külön folyamat)    ├── log_viewer/             # Logs panel
    ├── process_explorer/       # Process Monitor
    ├── bus_inspector/          # Message Bus panel
    ├── plugin_manager_ui/      # Plugin Manager panel
    └── bus_graph/              # Bus Graph vizualizáció
```

## Fő funkciók

- **Dock rendszer (egui_dock)** — minden plugin saját panelt/ablakot kaphat a
  fő ablakon belül (natív egui szövegpanel vagy WebView2 panel HTML-lel/URL-lel).
- **Host kernel** — a fő program csak infrastruktúra: dock, message bus,
  plugin-folyamatok kezelése, service-ök. Minden panel és domain logika plugin.
- **Message Bus** — pub/sub topicokon; Rust pluginek C-ABI callbackkel,
  Python pluginek JSON IPC-vel közlekednek rajta. `"*"` topicra feliratkozva
  minden üzenet megfigyelhető.
- **Host service-ök buszon** — a kernel `log.line`, `process.snapshot`,
  `plugin.registry`, `bus.snapshot`, `host.status` snapshotokat publikál, és
  kiszolgálja a `process.kill`, `plugin.load`, `plugin.unload`,
  `plugin.refresh` kéréseket. Erről élnek a panel-pluginek.
- **Webview2 panelek** — a pluginek saját frontendet nyithatnak (HTML vagy URL).
- **Részletes logolás** — a host minden fontos eseményt naplóz: plugin betöltés,
  bus-üzenetek, folyamat-események, WebView2 létrehozás, panic-ek backtrace-szel.

## Logolás

A log egyszerre három helyre megy:

1. **Fájl**: `logs\chart-host.log` a `host.exe` mellett (törlés nélkül, futás
   szerint fűzve) — bővíthető diagnosztikához.
2. **Konzol**: terminálból indítva látható.
3. **Logs panel** (`log_viewer` plugin): valós idejű, színezett nézet,
   szűréssel, exporttal és „Open file” gombbal. A kernel minden sort
   publikál a `log.line` busz-topicon, erre él a plugin.

Részletesség szabályozása a `RUST_LOG` környezeti változóval:

```sh
# alap (info a külső crate-ektől, debug a hosttól)
host.exe
# maximális részletesség
RUST_LOG=trace host.exe
# csak a host debug, a webview-lib csendes
RUST_LOG="debug,wry=warn,webview2=warn" host.exe
```

## Plugin API

### Rust plugin

A plugin egy `cdylib`-ként épül, és exportálja a `plugin_init` függvényt:

```rust
use kroner_plugin_api::HostApi;

#[no_mangle]
pub unsafe extern "C" fn plugin_init(api: *const HostApi) -> i32 {
    let host = &*api;
    // publish / subscribe / register_process / open_webview_panel ...
    0 // 0 = siker
}
```

A `kroner_plugin_api` crate (crates.io-n közzétéve) C-ABI-kompatibilis `HostApi` struktúrát ad, így a plugin
tiszta C-kötéssel is írható, nem csak Rustban.

**Folyamat-modell:** minden Rust DLL-plugin a `plugin_runner.exe` nevű külön
folyamatban fut, nem a hostban. A runner tölti be a DLL-t, a host localhoston
JSON-üzenetekkel beszél vele. Ezért minden pluginnak saját PID-je és valódi
CPU/RAM-értéke van a Processes táblában, és egy hibás DLL nem viszi magával a
hostot. A `plugin_runner.exe`-nek a host mellett kell lennie
(`cargo build --workspace` mindkettőt elkészíti).

### Python plugin

A Python plugin egy külön processz; a host `python -u plugin.py`-ként indítja,
és stdin/stdout-on JSON sorokat (`PythonIpcMessage`) vált vele:

```json
{"type": "bus_publish", "topic": "demo.topic", "payload": {"tick": 1}}
{"type": "bus_subscribe", "topic": "demo.topic"}
{"type": "ui_text", "panel_id": "py_panel", "text": "Hello"}
{"type": "open_webview", "panel_id": "pv", "title": "Demo", "url_or_html": "<html>...", "is_html": true}
{"type": "register_process", "pid": 1234, "name": "worker"}
```

**Fontos:** egy Rust pluginen belüli Python alplugin kizárólag a szülő Rust
plugin lokális API-ját kapja meg, soha a host `HostApi` pointerét.

### Közös UI-készlet (plugin panelek)

A host minden panelt ugyanazzal a témával és komponensekkel rajzol, a pluginek
ugyanezeket kapják meg. Egy plugin egy `UiNode` fát küld (JSON), a host
kirajzolja:

```json
{"type": "ui_render", "panel_id": "my_panel", "title": "My panel", "root": {
  "type": "column", "children": [
    {"type": "heading", "text": "Hello"},
    {"type": "card", "title": "Actions", "children": [
      {"type": "button", "id": "go", "text": "Go", "variant": "primary"}
    ]}
  ]}}
```

Elemek: `column`, `row`, `card`, `heading`, `label`, `badge`, `button`,
`text_input`, `checkbox`, `select`, `slider`, `progress`, `key_value`, `table`,
`code`, `separator`, `spacer`, plusz az 1.1 újdonságok: `rich_table`
(soronkénti action gombokkal), `log_view` (virtualizált, színezett log) és
`bus_graph` (három oszlopos gráf). A szövegek levágódnak `…`-tal (hoverre
teljes szöveg), a táblázatok oszlopai átméretezhetők.

Interakciók a `ui.event.<panel_id>` buszon érkeznek, a payloadban `widget_id`,
`kind` (`click`, `change`, `submit`, `toggle`, `select`) és `value`.
Rust pluginből a `render_panel` és `close_panel` C-API hívások ugyanezt adják.

Az ablakok nem váltanak maguktól fókuszt: háttérből érkező panel a dockba
kerül, de az aktív tab nem változik. Fókuszt csak a Window menü vagy a
felhasználó kattintása ad.

## SDK crates (crates.io)

A moduláris host SDK-ja három közzétett crate-ból áll (v1.0.0 publikálva,
a workspace-ben már az 1.1.0):

| Crate | Leírás |
|-------|--------|
| [`kroner_plugin_api`](https://crates.io/crates/kroner_plugin_api) | Közös protokoll: C-ABI `HostApi`, `UiNode`/`UiEvent`, `RunnerMessage`, `support` modul |
| [`kroner_ui_kit`](https://crates.io/crates/kroner_ui_kit) | Közös egui téma és komponensek (kártyák, táblák, badge-ek, panel-renderelő) |
| [`kroner_plugin_runner`](https://crates.io/crates/kroner_plugin_runner) | Folyamat-izolált Rust plugin futtató bináris (`plugin_runner`) |

```sh
cargo add kroner_plugin_api
cargo add kroner_ui_kit
cargo install kroner_plugin_runner
```

## Build és futtatás

```sh
cargo build --workspace
# A plugin DLL-ek a plugin mappába másolása (debug):
powershell -ExecutionPolicy Bypass -File scripts\sync_plugins.ps1
# Fő alkalmazás:
target\debug\host.exe
```

## Használat

1. Indítsd el a `host.exe`-t — indításkor létrejön a fix plugin mappa:
   `plugins\` közvetlenül az exe mellett (pl. `target\debug\plugins\`).
2. Tedd a betölteni kívánt plugineket ebbe a mappába (`.dll`, `.so` vagy
   `.py`). A workspace pluginjait a `scripts\sync_plugins.ps1` másolja át a
   build után.
3. **Első indításkor** a host automatikusan betölt minden plugint a mappából
   (így a friss telepítés azonnal működő panelekkel indul). Utána a mentett
   session dönt: amit egyszer betöltesz, a következő indításkor magától
   jön; az **Unload** eltávolítja a mentésből is.
4. A **Plugins** panel (`plugin_manager_ui` plugin) listázza a mappa
   tartalmát — **Load / Unload** gombokkal, a betöltötteknél pid és
   topicok látszanak.
5. A **Message Bus** panel (`bus_inspector` plugin) publikál/figyel;
   a **Processes** panel (`process_explorer`) a folyamatokat kezeli
   (Kill / Unload), a **Logs** panel (`log_viewer`) az élő logot mutatja,
   a **Bus Graph** (`bus_graph`) a busz forgalmát rajzolja.

A fejlesztés során a build után a sync script másol:

```sh
cargo build --workspace
powershell -ExecutionPolicy Bypass -File scripts\sync_plugins.ps1
```
(Debug exehez `target\debug\plugins\`, release exehez
`powershell ... sync_plugins.ps1 release`.)

A rendszer teljesen felhasználás-független: nincs beépített domain-logika,
csak busz, panelkezelés és folyamatmonitorozás.

## Licenc

A projekt kettős licenc alatt érhető el: **MIT** vagy **Apache-2.0**
(tetszés szerint választható) — lásd `LICENSE-MIT` és `LICENSE-APACHE`.
A közzétett SDK crate-ek (`kroner_plugin_api`, `kroner_ui_kit`,
`kroner_plugin_runner`) ugyanezt a duál licencet használják.
