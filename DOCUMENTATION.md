# Kroner Host: Teljes Rendszer-, Üzemeltetési és Fejlesztői Dokumentáció

> Egy felhasználásfüggetlen, nagy teljesítményű, mikrokerneles asztali munkakeretrendszer (Rust + `egui_dock` + `WebView2` + folyamat-izolált Rust és Python pluginok + központi üzenetbusz).

---

## Tartalomjegyzék

1. [Rendszerarchitektúra és Alapelvek](#1-rendszerarchitektúra-és-alapelvek)
2. [Könyvtárstruktúra](#2-könyvtárstruktúra)
3. [Folyamatmodell és Izoláció](#3-folyamatmodell-és-izoláció)
4. [A Főalkalmazás Funkciói (UI és Rendszerpanelek)](#4-a-főalkalmazás-funkciói-ui-és-rendszerpanelek)
5. [Üzemeltetés, Build és Diagnosztika](#5-üzemeltetés-build-és-diagnosztika)
6. [Plugin Fejlesztői Útmutató — Rust / C-ABI](#6-plugin-fejlesztői-útmutató--rust--c-abi)
7. [Plugin Fejlesztői Útmutató — Python](#7-plugin-fejlesztői-útmutató--python)
8. [Közös Deklaratív UI-készlet (`UiNode` és `UiEvent`)](#8-közös-deklaratív-ui-készlet-uinode-és-uievent)
9. [WebView2 Panelek Használata](#9-webview2-panelek-használata)
10. [Hierarchikus Al-pluginok (Rust plugin → izolált Python al-plugin)](#10-hierarchikus-al-pluginok-rust-plugin--izolált-python-al-plugin)
11. [Protokoll Referencia (`RunnerMessage` és `PythonIpcMessage`)](#11-protokoll-referencia-runnermessage-és-pythonipcmessage)
12. [Hot Reload (Phase 5)](#12-hot-reload-phase-5)

---

## 1. Rendszerarchitektúra és Alapelvek

A `Kroner Host` egy **mikrokerneles** elvű hoszt alkalmazás: maga a főprogram (`host`) nem tartalmaz üzleti logikát, kizárólag az alábbi alapszolgáltatásokat nyújtja:

* **Egységes, dockolható munkaterület** (`eframe` / `egui` + `egui_dock`): több panel elrendezése egyetlen ablakon belül.
* **Központi Üzenetbusz (Message Bus)**: topic-alapú Publish/Subscribe adatcsere a modulok között, valós idejű forgalomstatisztikával.
* **Folyamatfigyelő (Process Monitor)**: minden betöltött plugin és regisztrált alfolyamat CPU/RAM/állapot követése és leállítása.
* **Hibrid Frontend**: a pluginok felületet építhetnek a beépített deklaratív UI-készlettel (`UiNode`), vagy beágyazhatnak teljes értékű **WebView2** (`wry`) ablakot.
* **Szigorú folyamat-izoláció**: sem a Rust, sem a Python pluginok nem futnak a host memóriaterében, így egy plugin összeomlása vagy fagyása nem állítja le a főablakot.

```mermaid
flowchart TB
    subgraph HOST["Host Process (host.exe)"]
        UI["egui + egui_dock Workspace - Bus Graph, Processes, Bus, Logs, Plugins"]
        WV["WebView2 Child Windows (wry)"]
        BUS["Central Message Bus (Pub/Sub + Rate EMA)"]
        PM["Process Registry (sysinfo metrics + Kill)"]
        LOG["Non-blocking LogBridge (stdout + file + UI Logs)"]
        WD["UI Watchdog & Panic Hook"]
        UI <--> BUS
        UI <--> PM
        UI <--> WV
        WD --> LOG
    end

    subgraph RUST_PROC["Isolated Rust Plugin Process (plugin_runner.exe)"]
        RUNNER["Runner TCP Client & C-ABI Bridge"]
        DLL["Native Plugin (.dll / .so) - plugin_init / plugin_shutdown"]
        RUNNER <-->|"HostApi vtable (C-ABI)"| DLL
    end

    subgraph SUB_PY["Isolated Python Sub-plugin (Optional)"]
        SUB["Sub-plugin Script - csak a Rust plugin sub_api-ját látja, HostApi-t NEM"]
    end

    subgraph PY_PROC["Isolated Python Plugin Process (python -u)"]
        PY["Standalone Python Plugin (.py)"]
    end

    BUS <-->|"localhost TCP (JSON lines + base64 payload)"| RUNNER
    PM -.->|"PID tracking & Kill"| RUST_PROC
    DLL <-->|"Local sub_api (PyO3 vagy stdin/stdout)"| SUB
    DLL -.->|"register_process(sub_pid)"| PM

    BUS <-->|"stdin / stdout (JSON lines)"| PY
    PM -.->|"PID tracking & Kill"| PY_PROC
```

---

## 2. Könyvtárstruktúra

A repository egyetlen Cargo workspace-ként szerveződik:

```text
kroner-host/
├── Cargo.toml                  # Workspace definíció (plugin_api, ui_kit, host, plugin_runner)
├── README.md                   # Rövid áttekintő és gyorsindítás
├── DOCUMENTATION.md            # Ez a teljes dokumentáció
├── assets/
│   └── icon.svg                # Alkalmazás ikon
├── plugin_api/                 # kroner_plugin_api crate: közös ABI + IPC protokoll + UI-kit típusok
│   └── src/lib.rs              # HostApi, UiNode, UiEvent, PythonIpcMessage, RunnerMessage
├── ui_kit/                     # kroner_ui_kit crate: közös téma, komponensek és UiNode JSON renderelő
├── host/                       # Főalkalmazás (host.exe)
│   ├── build.rs                # Windows erőforrás / build script
│   └── src/
│       ├── main.rs             # eframe app, egui_dock, menü, WebView2 életciklus, UI watchdog
│       ├── bus.rs              # MessageBus, BusSnapshot, exponenciális sebesség-átlagolás
│       ├── bus_graph.rs        # 3-oszlopos Bus Graph vizualizáció és barycenter rendezés
│       ├── plugin_manager.rs   # Plugin felderítés, plugin_runner indítás, Python IPC híd
│       ├── process_monitor.rs  # ProcessRegistry, sysinfo metrikák, Kill
│       └── logging.rs          # 3-irányú nem-blokkoló naplózás + Windows QuickEdit tiltás
├── plugin_runner/              # kroner_plugin_runner crate: izolált futtató környezet Rust DLL-ekhez (plugin_runner.exe)
│   └── src/main.rs             # TCP kliens, libloading, HostApi C-ABI híd
└── scripts/                    # sync_plugins.ps1: a beépített plugin DLL-ek telepítése
```

---

## 3. Folyamatmodell és Izoláció

### 3.1 Rust plugin életciklusa (`plugin_runner.exe`)

A Rust `.dll` / `.so` pluginokat **nem** közvetlenül a `host.exe` tölti be, hanem minden egyes Rust pluginhoz elindul egy külön `plugin_runner.exe` folyamat. Ennek három fő előnye van:
1. **Crash-védelem:** Ha a DLL szegmentációs hibával vagy pánikkal elszáll, csak a saját `plugin_runner.exe` folyamata áll le.
2. **Valódi erőforrás-mérés:** A `Processes` panel minden Rust plugint külön PID-del, külön CPU% és RAM értékkel mér.
3. **Tiszta eltávolítás (`Unload`):** A DLL memóriafelszabadítása folyamatkilépéssel történik.

```mermaid
sequenceDiagram
    autonumber
    participant UI as Host UI
    participant PM as PluginManager (bg thread)
    participant PR as plugin_runner.exe
    participant DLL as Plugin (.dll/.so)

    UI->>PM: load_rust_plugin(path)
    PM->>PM: TcpListener::bind("127.0.0.1:0")
    PM->>PR: spawn plugin_runner <port>
    PR->>PM: TCP connect (10s timeout)
    PM->>PR: RunnerMessage::Load { path }
    PR->>DLL: libloading::Library::new(path)
    PR->>DLL: plugin_init(&HostApi)
    DLL-->>PR: return 0 (siker)
    PR->>PM: RunnerMessage::Loaded { code: 0 } (10s timeout)
    PM->>UI: LoadedPlugin regisztrálása + PID a Process Monitorba

    Note over PM,DLL: Futás közben: BusEvent / Publish / RenderPanel / OpenWebview

    UI->>PM: unload_plugin(path)
    PM->>PM: Bus leiratkozás (unsubscribe_owner)
    PM->>PR: RunnerMessage::Shutdown
    PR->>DLL: plugin_shutdown() (ha exportálva van)
    PR-->>PM: process exit
    Note over PM: Ha 1500 ms után is él -> kill_tree(pid) (taskkill /T: gyerekfolyamatokkal)
    Note over PM: A plugin által regisztrált gyerek-PID-ek is leállnak (kill_children_of)
    PM->>UI: ClosePluginPanels { owner }
```

### 3.2 Python plugin életciklusa

A Python pluginok külön OS processzként indulnak `python -u <script_path>` formában (pufferelés nélküli `stdin`/`stdout`).
* A host induláskor automatikusan megkeresi az első működő Python értelmezőt (`python`, `py -3`, `python3`) egy valódi `print('probe_ok')` próbafuttatással, így kiszűri a Windows Store üres `python.exe` stubját (amely 9009-es kóddal azonnal kilép).
* Két dedikált szál kezeli az I/O-t pluginonként: egy író szál továbbítja a feliratkozott `BusEvent`-eket a Python `stdin`-jére, egy olvasó szál pedig soronként feldolgozza a Python `stdout`-ról érkező JSON parancsokat (`PythonIpcMessage`).
* A host indítás után egyszer (`config` capability birtokában) átküldi a plugin saját `plugins/<név>.config.toml` fájljának JSON-formáját (`config` üzenet, lásd [11.1](#111-pythonipcmessage-python-stdin--stdout-json-sorok)); a plugin ezt tárolja, futás közben nem frissül.
* Ha a Python folyamat magától kilép, a host automatikusan törli a betöltött listából, leiratkoztatja a buszról és bezárja minden megnyitott paneljét.

### 3.3 Gyerekfolyamatok és a spawn-környezet (kill-fa, env-whitelist)

* **Kill-fa:** a plugin unloadja (vagy a folyamat-figyelőben történő leállítása) a plugin **teljes folyamatfáját** leállítja: a `Shutdown` üzenet után még élő plugin-folyamatot a host `taskkill /T /F`-szel (Windows) szünteti meg, amely a plugin által *regisztrálatlanul* spawnolt gyerekfolyamatokat is eléri; a `register_process`-szel regisztrált PID-eket pedig mindig kilövi a host, akkor is, ha maga a plugin már kilépett. A host exitkor a job object (KILL_ON_JOB_CLOSE) mindent lezár még kemény összeomlásnál is.
* **Env-whitelist:** alapból a plugin-folyamatok a host teljes környezetét öröklik (visszafelé kompatibilis). Ha a host környezetében be van állítva a `KRONER_ENV_ALLOW_PREFIX` változó (vesszővel elválasztott prefixlista, pl. `KRONER_,MY_BRIDGE_`), akkor a spawnolt plugin-folyamatok **csak** a mindig-safe neveket (`PATH`, `TEMP`, `APPDATA`, `USERPROFILE`, …) és a megadott prefixekkel induló változókat öröklik — minden más (pl. véletlenül a hostba került titok) nem szivárog a pluginokba és onnan a worker-folyamataikba.

---

## 4. A Főalkalmazás Funkciói (UI és Rendszerpanelek)

### 4.1 Dock rendszer és Ablakkezelés
* **Munkaterületek (workspace):** Négy előre beállított elrendezés, amelyek között az **F1–F4** billentyűkkel (vagy a **Workspace** menüből) lehet váltani. A fülsor alatt az állapotsor mutatja az aktuális munkaterületet.
  | Billentyű | Név | Tartalom |
  |---|---|---|
  | `F1` | Overview | Bus Graph, Processes, Message Bus, Logs; jobb oldalon Plugins |
  | `F2` | Plugins | Plugins; jobb oldalon Processes és Logs |
  | `F3` | Bus | Bus Graph; jobb oldalon Message Bus |
  | `F4` | Logs | Logs; jobb oldalon Processes |
* **Átnevezés:** a **Workspace → Rename current…** menüpont megnyitja a párbeszédablakot. Enter vagy **OK** menti az új nevet, Esc vagy **Cancel** elveti. Az üres név nem menthető. Az új név a mentett elrendezéssel együtt megmarad újraindítás után is, és a munkaterületek sorszáma (`F1`–`F4`) nem változik.
* Egy panel mindig csak egy munkaterületen található meg: a Window menü és a háttérből érkező frissítések a megfelelő munkaterületre viszik. Új, háttérből érkező panel az **aktív** munkaterületre kerül, az aktív fül nem változik.
* A WebView panelek csak az aktív munkaterületen láthatók; munkaterület-váltáskor a többi webview automatikusan elrejtődik.
* **Mentés:** a munkaterületek elrendezése (a fülek sorrendje, a felosztások és az aktív munkaterület) a `workspaces.bin` fájlba kerül, a `host.exe` mellé. A módosításokat legfeljebb 2 másodpercen belül, illetve kilépéskor menti. Újraindításkor ez áll vissza.
* A plugin-panelek és a WebView-ek tabjai is bekerülnek a mentésbe. Amíg a plugin újra nem indult, a tab „Waiting for plugin…” feliratot mutat; a plugin indulása után ugyanabba a tabba kerül vissza a tartalma.
* **Plugin-session:** a betöltött pluginek listája — capability-ikkel együtt — a `plugins.session.json` fájlba kerül (a `host.exe` mellé), és a host következő indításakor automatikusan újratöltődik. **A manifest elsődleges:** a session-ben mentett capability-készlet csak akkor érvényesül, ha a pluginnak nincs manifestje (elveszett/törölt `plugin.toml`); ha a manifest és a session szétcsúszik, a **manifest nyer** (deny by default marad), és a döntés a logba kerül — így egy patchelt `plugin.toml` a következő loadnál érvénybe lép, session-törlés nélkül. **Unload** eltávolítja a pluginot a listából; ha a plugin maga áll le (összeomlik, Kilép), a listában marad, és a következő indításkor újra elindul. (Régi, csak útvonalakat tartalmazó session fájl is beolvasható; ilyenkor a capability-k a manifestből jönnek.)
* Windows-on a plugin-folyamatok a host folyamatához vannak kötve (job object): a host bezárásakor vagy összeomlásakor egyikük sem marad futva.
* Az alapértelmezett elrendezéshez visszatérni a `workspaces.bin` törlésével lehet; a pluginek automatikus indítását a `plugins.session.json` törlésével lehet kikapcsolni (a program újraindítás után újra létrehozza őket).
* **Átrendezés:** A fülek áthúzhatók, feloszthatók (`split`), és a natív `egui` panelek külön lebegő ablakba is kihúzhatók. (A `WebView2` panelek a főablak HWND gyermekablakai, ezért ezeknél `allowed_in_windows = false`, azaz a főablakon belül dokkolva maradnak.)
* **Fókuszvédelem:** Amikor egy plugin a háttérből új panelt hoz létre (`ensure_tab`), a tab a fókuszált levélbe kerül a háttérben, de **soha nem váltja át** az éppen nézett aktív fület.
* **Bezárt plugin-panelek megőrzése:** Ha a felhasználó bezár egy natív plugin-panelt (`PluginPanel`), az bekerül a `dismissed_panels` halmazba; a plugin továbbra is frissítheti a tartalmát, de a tab nem ugrik vissza magától. A felső **`Window`** menüből bármikor visszanyitható és fókuszálható.
* **Alsó állapotsor:** Folyamatosan mutatja a betöltött pluginok számát és az aktív folyamatok számát.

### 4.2 A Rendszerpanelek — Mostantól Pluginekként

A korábban a hostba épített 5 rendszerpanel a **plugin migráció** (Phase 3) óta
külön plugin folyamatban él a `plugins/` mappában. A host kernel ezeknek csak
adatot szolgáltat: a `kernel/services.rs` a buszon publikálja a snapshotokat
(`log.line`, `process.snapshot`, `plugin.registry`, `bus.snapshot`,
`host.status`), és kiszolgálja a kéréseket (`process.kill`, `plugin.load`,
`plugin.unload`, `plugin.refresh`). A busz `"*"` wildcard topicja minden
üzenetet láthatóvá tesz.

| Panel | Plugin | Forrás |
| :--- | :--- | :--- |
| **Bus Graph** | `plugins/bus_graph` | gráf-rajz: `ui_kit/src/bus_graph.rs` |
| **Processes** | `plugins/process_explorer` | kérés: `process.kill`, `plugin.unload` |
| **Message Bus** | `plugins/bus_inspector` | wildcard (`*`) feliratkozás + publish |
| **Plugins** | `plugins/plugin_manager_ui` | kérések: `plugin.load`, `plugin.unload`, `plugin.refresh` |
| **Logs** | `plugins/log_viewer` | `log.line` feed + export |

A WebView2 natív gyerekablakok kezelése (létrehozás, bounds/visibility sync)
kernel-infrastruktúra (`kernel/app.rs`); bármely plugin `webview = true`
capability-vel nyithat WebView panelt az `open_webview` API-n keresztül.

#### Bus Graph (Adatforgalmi gráf)
Három oszlopban jeleníti meg a busz topológiáját:

```mermaid
flowchart LR
    subgraph P["PUBLISHERS (bal oszlop)"]
        P1["plugin"]
        P2["HostUI"]
    end
    subgraph T["TOPICS (középső oszlop)"]
        T1["custom.topic"]
        T2["ui.event.my_panel"]
        T3["process.kill"]
    end
    subgraph S["SUBSCRIBERS (jobb oszlop)"]
        S1["plugin_a"]
        S2["plugin_b"]
    end

    P1 -->|"msg/s · B/s (kék / narancs >20KB/s)"| T1
    P2 -->|"msg/s · B/s"| T2
    P2 -->|"msg/s · B/s"| T3
    T1 -.->|"feliratkozás"| S1
    T2 -.->|"feliratkozás"| S1
    T3 -.->|"feliratkozás"| S2
```

* **Sebességbecslés:** Exponenciális mozgóátlag (`RATE_TAU = 2.0` másodperc időállandóval), így ha egy plugin leállítja a küldést, a `msg/s` és `bytes/s` mutatók fokozatosan nullára csengenek le.
* **Vizuális jelzések:** A küldő → topic görbe vastagsága logaritmikus a bájtsebességgel (`1.0–10.0 px`). `20 KB/s` (`HEAVY_BYTES_PER_SEC = 20_000.0`) felett a vonal narancssárgára (`ACCENT`) vált. A vonal fölé vitt egérnél részletes tooltip jelenik meg.
* **Kereszteződés-minimalizálás (`order_columns`):** Amikor az összes kapcsolat száma ≤ `400` (`MAX_LINKS_FOR_ORDERING`), a megjelenítő `6` előre-hátra **barycenter-rendezési** kört futtat (`senders → topics → subscribers` és vissza), hogy a lehető legkevesebb vonal keresztezze egymást.
* **Táblázat alul:** A `Traffic per topic` táblázat bájtsebesség szerint csökkenő sorrendben listázza az összes `(sender, topic)` párost.
* **Host-forgalom lejárata:** A `HostUI` feladó élei (a Message Bus panelről vagy a plugin-panelek eseményeiből származó forgalom) **60 másodperc** tétlenség után automatikusan eltűnnek a gráfról (`HOST_EDGE_IDLE_TTL`). A plugin-élek a plugin unloadjáig megmaradnak. Egy plugin unloadjakor a forgalmi előzményei is törlődnek.

#### Processes (Folyamatfigyelő)
* Külön háttérszál frissíti másodpercenként a `sysinfo` adatokat (így egy lassú OS-szintű folyamatlekérdezés sem akasztja meg a UI-t; `300 ms` feletti frissítésnél `WARN` napló születik).
* Oszlopok: `PID`, `Name`, `Parent` (`System`, `Host`, vagy a regisztráló plugin neve), `Label`, `Group` (opcionális `register_process_meta` metadata), `CPU %`, `RAM (KB)`, `Status`, és akció-gomb.
* **Szűrés:** a szűrőmező a `Name`, `Parent`, `Label` és `Group` mezőkre illeszkedik — a `Group`-ba írt run-id-val egy futás összes worker-folyamata együtt szűrhető.
* **Akció:** a plugin-folyamatoknál (Python és Rust `plugin_runner.exe`) **Unload** (rendes leállítás: `plugin_shutdown`, feliratkozások törlése, panelek bezárása; a plugin spawnolt gyerekfolyamataival együtt, lásd [3.3](#33-gyerekfolyamatok-és-a-spawn-környezet-kill-fa-env-whitelist)), minden más folyamatnál **Kill**. A `Host Kernel` saját sora akció nélkül jelenik meg.
* Mivel minden Rust plugin külön folyamat, a CPU- és RAM-értékek a plugin saját értékei, nem a hosté.

#### Message Bus
* **Publish kártya:** `Topic` mező (Enter-rel is küldhető) mellett legördülő lista az ismert topicokról (a feliratkozók számával, pl. `browser.open (1 sub)`), alatta gyorsválasztó gombok a 10 legfontosabb topicra.
* **Payload:** élő formátum-jelvény (`JSON` / `Invalid JSON` / `Text`), `{}` gyorsbeillesztés, `Clear` gomb. Enter-rel azonnal elküldhető.
* **Recent messages:** a legutóbbi max `300` üzenet fordított időrendben. Szűrhető topic szerint (legördülő) és szabad szóval (küldő, topic, payload). A topic kattintással a Publish mezőbe kerül; a **Use** gomb topicot és payloadot visszatölti szerkesztésre, a **Resend** azonnal újraküldi.
* Minden küldés `HostUI` feladóként történik.

#### Plugins
* Fix plugin mappa: `plugins/` közvetlenül a futó `host.exe` mellett (első induláskor automatikusan létrejön).
* Támogatott fájltípusok: `.dll` (Windows), `.so` (Linux) és `.py` (Python).
* A betöltött moduloknál látszik a PID és a feliratkozott topicok listája, valamint az **Unload** gomb.
* **Hot Reload (Phase 5):** a fejléc **Auto Reload** jelölőnégyzete kapcsolja az automatikus újratöltést (alapból be), a betöltett pluginek sorában a **Reload** gomb manuális újratöltést indít. Sikeres reload után a plugin sora 3 másodpercig **Reloaded** jelvényt mutat, és a build hiba a panel tetején piros badge-ként jelenik meg (a plugin ekkor is fut). Részletek: [12. fejezet](#12-hot-reload-phase-5).
* A Rust pluginek **háttérben** indulnak: a betöltés alatt az elérhető listában `Starting` jelzés látszik, a sikeres indítás után `Loaded`. A hiba üzenete a státuszsorban jelenik meg, és néhány másodperc után eltűnik.
* A típusjelzés (`RUST` / `PYTHON`) egységes színes chip.

#### Logs
* Legfeljebb `2000` sort tart a memóriában.
* Szabad szavas keresőmező (`Filter…`), `Debug / trace` kapcsoló, **Open file** gomb (megnyitja a `logs\kroner-host.log` fájlt az alapértelmezett szerkesztőben) és **Clear view**.

---

## 5. Üzemeltetés, Build és Diagnosztika

### 5.1 Követelmények
* **Rust toolchain** (`cargo`, `rustc`, edition 2021).
* **Windows WebView2 Runtime** (Windows 10/11-en általában előtelepített; `WebView2Loader.dll` a `target/...` mappába kerül buildkor).
* **Python 3** (csak Python pluginokhoz): `python`, `py -3` vagy `python3` legyen elérhető és működőképes.

### 5.2 Build és telepítés

```powershell
# Teljes workspace fordítása (debug)
cargo build --workspace

# Teljes workspace fordítása (release - éles teljesítményhez ajánlott)
cargo build --workspace --release

# Unit tesztek futtatása
cargo test --workspace
```

**Szükséges futásidejű fájlstruktúra** (a `target\debug\` vagy `target\release\` mappában):
```text
app_dir/
├── host.exe              # Főalkalmazás
├── plugin_runner.exe     # KÖTELEZŐ a host mellett (Rust DLL-ekhez)
├── WebView2Loader.dll    # WebView2 betöltő (build automatikusan másolja)
├── logs/
│   └── kroner-host.log    # Automatikusan létrejövő naplófájl
└── plugins/              # Ide kerülnek a .dll / .so / .py pluginok
    ├── log_viewer.dll          # Beépített panelpluginek
    ├── process_explorer.dll
    ├── bus_inspector.dll
    ├── plugin_manager_ui.dll
    └── bus_graph.dll
```

Beépített pluginok bemásolása debug build után:
```powershell
powershell -ExecutionPolicy Bypass -File scripts\sync_plugins.ps1
.\target\debug\host.exe
```

> **Első indítás:** ha még nincs `plugins.session.json`, a host minden
> megtalált plugint automatikusan betölt — a friss telepítés azonnal
> működő panelekkel indul.

### 5.3 Naplózás és `RUST_LOG`

A naplózás (`host/src/logging.rs`) három célba ír egyszerre nem-blokkoló módon (`tracing_appender::non_blocking`):
1. `logs\kroner-host.log` (hozzáfűzve, törlés nélkül).
2. `stdout` (terminálból indítva).
3. A **Logs** panel (`log_viewer` plugin), amely a kernel `log.line` topicját figyeli.

> **Windows stabilitási védelem:** A host induláskor letiltja a konzolablak *QuickEdit* módját (`disable_console_quick_edit`), és az összes `stdout` írást háttérszálon végzi, hogy egy véletlen egérkijelölés a parancssorban soha ne tudja megfagyasztani a grafikus felületet.

Részletesség szabályozása környezeti változóval (alapértelmezett: `info,host=debug`):
```powershell
# Alapértelmezett
.\target\debug\host.exe

# Maximális diagnosztika (minden trace esemény)
$env:RUST_LOG="trace"; .\target\debug\host.exe

# Csak a host debug, a WebView könyvtárak halkítása
$env:RUST_LOG="debug,wry=warn,webview2=warn"; .\target\debug\host.exe
```

### 5.4 Watchdog és Pánik-kezelés
* **UI Watchdog:** 2 másodpercenként ellenőrzi a `UI_FRAME_COUNTER` számlálót. Ha nem nő, kér egy repaintet és vár még 2 másodpercet; ≥ 4 másodperces elakadásnál `ERROR` bejegyzést ír (`Watchdog: UI THREAD STALLED`).
* **Frame időmérés:** `> 150 ms` frame időnél `WARN` (`Slow UI frame`), `> 1000 ms` frame-ek közötti szünetnél `WARN` (`Frame gap`) kerül a logba.
* **Pánik Hook:** Bármely szálon bekövetkező Rust pánik teljes `Backtrace`-szel bekerül a `kroner-host.log` fájlba.

### 5.5 Gyakori üzemeltetési hibák

| Hiba / Tünet | Ok | Megoldás |
| :--- | :--- | :--- |
| `plugin_runner.exe not found` | Csak a `host` lett buildelve | Futtasd a `cargo build --workspace` parancsot, és tartsd a `plugin_runner.exe`-t a `host.exe` mellett. |
| `No working Python interpreter found` | Nincs Python a PATH-ban, vagy a Microsoft Store stub aktív | Telepítsd a Python 3-at (`PATH`-ba véve), vagy kapcsold ki a Windows *App execution aliases* alatt a `python.exe` stubot. |
| A webview panel üres / nem nyílik | a plugin manifestjében nincs `webview = true` capability | Tedd a plugin `plugin.toml`-jába a `[capabilities]` alá a `webview = true` sort, és töltsd újra. |
| A WebView2 panel eltűnik húzás közben | Tudatos villódzásgátló | Lebegő ablakoknál és ablakmozgatás közben a gyermek WebView2 elrejtőzik, elengedéskor azonnal visszatér. |

---

## 6. Plugin Fejlesztői Útmutató — Rust / C-ABI

A natív Rust (vagy bármilyen C-ABI-t beszélő nyelvű) plugin egy dinamikus könyvtár (`cdylib`), amely a `plugin_api::HostApi` struktúrán keresztül kommunikál a futtató környezettel.

### 6.1 Projekt beállítás (`Cargo.toml`)

```toml
[package]
name = "my_rust_plugin"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[dependencies]
kroner_plugin_api = { version = "1.0.0", path = "../../plugin_api" }
```

### 6.2 Belépési és kilépési pontok

* **`plugin_init(api: *const HostApi) -> i32`** *(kötelező)*: Betöltéskor hívódik meg. `0` = sikeres inicializálás; bármilyen más érték esetén a host hibának tekinti és leállítja a `plugin_runner` folyamatot.
* **`plugin_shutdown()`** *(opcionális)*: `Unload` esetén hívódik meg közvetlenül a folyamat kilépése előtt, erőforrások/gyermekfolyamatok lezárására.

### 6.3 A `HostApi` vtable mezői

| Függvény | Szignatúra / Szerep |
| :--- | :--- |
| `publish` | `(ctx, sender, topic, payload_ptr, payload_len)` — Üzenet küldése a buszra (tetszőleges bájtsorozat). |
| `subscribe` | `(ctx, topic, callback, user_data)` — Callback regisztrálása egy adott topicra. |
| `register_process` | `(ctx, pid, name, parent_plugin)` — Saját alfolyamat regisztrálása a `Processes` panelbe. |
| `register_process_meta` | `(ctx, pid, name, parent_plugin, metadata_json)` — Ugyanaz, opcionális strukturált metadata-val (`ProcessMeta` JSON: `{"label": .., "group": ..}`), amely a `Processes` panelben megjelenik és szűrhető. `metadata_json` lehet `NULL`. |
| `unregister_process` | `(ctx, pid)` — Alfolyamat eltávolítása a figyelőből. |
| `bus_request` | `(ctx, topic, payload, payload_len, reply_topic, request_id)` — Request/reply a buszon (aszinkron): a host envelope-be csomagolva publikálja a kérést a `topic`-ra; a válasz normál publish a `reply_topic`-ra, amire a plugin külön feliratkozik. Részletek lejjebb. |
| `get_config` | `(ctx, key, buf, buf_len) -> usize` — Érték olvasása a plugin saját `plugins/<név>.config.toml`-jából. Két fázis: `buf == NULL` esetén a visszaadott érték a szükséges méret; sikeres írásnál a írt bájtok száma; hiányzó kulcs/denied capability esetén `0`. Részletek lejjebb. |
| `open_webview_panel` | `(ctx, panel_id, title, url_or_html, is_html)` — WebView2 panel nyitása URL-lel (`false`) vagy HTML-lel (`true`). |
| `render_panel` | `(ctx, panel_id, title, ui_json)` — Natív `UiNode` panel létrehozása/frissítése JSON stringből. |
| `close_panel` | `(ctx, panel_id)` — Adott `panel_id`-jú natív vagy WebView panel bezárása. |
| `register_menu_item` | `(ctx, item_id, label, panel_id)` — Bejegyzés a host **Window** menüjébe. `panel_id` lehet `NULL`. |
| `has_capability` | `(ctx, capability: *const c_char) -> bool` — Igaz, ha a plugin birtokában van a megnevezett capability-nek (pl. `"webview"`). A host minden megvédett API-hívást megtagad, ha a capability hiányzik, így a plugin erről előzetesen meggyőződhet és szépen lefokozhatja a működését. |

#### Capability rendszer (Phase 4)

A host **capability-alapú jogosultságrendszert** használ: minden megvédett `HostApi` hívás (és a hozzá tartozó runner/IPC üzenet) előtt a host ellenőrzi, hogy a plugin birtokában van-e a szükséges capability. **Alapértelmezés: nincs capability** (deny by default) — manifest nélküli plugin egyetlen védett hívást sem tehet.

* A capability-ket a plugin `plugin.toml`-jának `[capabilities]` szekciójában deklarálja; a host betöltéskor beolvassa (a plugin fájl mellett: `<név>.plugin.toml`, illetve `<név>/plugin.toml`).
* A host a session-be (`plugins.session.json`) is menti a capability-ket, így autostartkor pontosan a korábban engedélyezett jogosultságokkal indulnak újra a pluginok.
* A megtagadt hívás `EPERM` hibaként logolásra kerül a plugin nevével (pl. `EPERM: capability denied`, mezők: `plugin`, `capability`).

| Capability | Manifest kulcs | Mit engedélyez |
| :--- | :--- | :--- |
| `bus.publish` | `bus_publish` (topiklista, nem üres = engedélyezve) | `publish` |
| `bus.subscribe` | `bus_subscribe` (topiklista) | `subscribe` |
| `webview` | `webview = true` | `open_webview_panel`, `render_panel` |
| `menu.item` | `menu_item = true` | `register_menu_item` |
| `process.spawn` | `process_spawn = true` | `register_process`, `register_process_meta`, `unregister_process` |
| `process.kill` | `process_kill = true` | (foglalt: későbbi kill API) |
| `config` | `config = true` | `get_config` (a konfigfájl csak capability birtokában kerül a plugin-folyamatba) |
| `fs.read` / `fs.write` | `fs_read` / `fs_write` (sandbox gyökerek) | (foglalt: későbbi fájl API) |
| `network.connect` / `network.listen` | `network_connect` / `network_listen` | (foglalt: későbbi hálózati API) |
| `notification` | `notification = true` | (foglalt: későbbi toast API) |
| `system.info` / `clipboard` | `system_info` / `clipboard` | (foglalt: későbbi rendszer/clipboard API) |

Példa manifest-részlet:

```toml
[capabilities]
bus_publish = ["demo.topic"]
bus_subscribe = ["demo.topic", "ui.menu"]
webview = true
menu_item = true
```

#### Plugin menüpontok (Window menü)

A plugin a `register_menu_item` hívással (Rust) vagy a `menu_item` üzenettel (Python) saját bejegyzést tesz a host **Window** menüjének **Plugin menu** szakaszába. A bejegyzés szövegét és viselkedését a plugin határozza meg:

* Ha a bejegyzéshez `panel_id` tartozik, a host kattintáskor megnyitja/fókuszba teszi a plugin adott paneljét.
* A host minden kattintást közzétesz a **`ui.menu`** topikon, `{"owner": "<plugin>", "item_id": "<id>"}` payloadtal. A plugin feliratkozhat rá, és tetszőleges műveletet végezhet (például megnyit egy WebView-ablakot, vagy újrarajzolja a paneljét).
* A bejegyzések a plugin futásáig élnek: unloadnál vagy a plugin folyamatának kilépésekor törlődnek. Újraindításkor a plugin ismét regisztrálja őket.

#### Plugin-konfigurációs fájl (`plugins/<név>.config.toml` + `get_config`)

A host pluginonként konfigfájlt olvas: a plugin fájlja mellett (deployed esetén a `plugins/` mappában) lévő **`<plugin_név>.config.toml`**-t (TOML). Olvasása capability-hez kötött: a manifest `[capabilities]` szekciójában `config = true` kell. A host betöltéskor beolvassa a fájlt, és (capability birtokában) a JSON-formáját átadja a plugin-folyamatnak; az API ebből a helyi snapshotból olvas, host round-trip nélkül. Hiányzó fájl = nincs konfig; hibás fájl figyelmeztetéssel eldobódik (soha nem állítja le a loadot). Futtatás közben a snapshot nem frissül.

```toml
# plugins/my_plugin.config.toml
retries = 3
ratio = 0.5

[mt5]
server = "Deriv-Demo"
terminals = ["C:/MT5"]
```

```rust
// A `[mt5] server` értéke JSON-ként: "Deriv-Demo"
if let Some(value) = kroner_plugin_api::support::get_config("mt5.server") {
    let server = value.as_str().unwrap_or("default");
}
// Teljes dokumentum, két fázissal:
let raw = kroner_plugin_api::support::get_config_raw("").unwrap();
```

A `support` réteg `get_config_raw` / `get_config` / `get_config_string` segédfüggvényeket kínál. A konfiguráció a `KRONER_*` env-változós paraméterátadás (path-gyökerek, kapcsolati paramok, titkok) host-oldali helyettesítője: az adat nem a folyamatkörnyezetben, hanem a plugin saját fájljában él.

#### Busz request/reply (`bus_request`)

A pubsub mellé korrelált request/reply is van. A `bus_request(topic, payload, reply_topic)` a kérést **envelope-ba** csomagolva publikálja a `topic`-ra:

```json
{"reply_to": "catalog.reply", "request_id": "req-0001", "payload_b64": "eyJwYWdlIjoxfQ=="}
```

* A válaszoló fél a `topic`-ra iratkozik fel a szokott módon, és a beérkező payloadot a `kroner_plugin_api::decode_bus_request`-sel bontja ki (`reply_to`, `request_id`, eredeti `payload` bájtok); sima (non-envelope) payloadokra `None`-t ad, így a régi parse-pálya változatlanul működik. A választ normál publish-ként a `reply_to` topicra küldi.
* A kérdező a választ a `reply_topic`-on kapja — erre külön fel kell iratkozni. Több párhuzamos kérésnél a válaszoló visszatükrözheti a `request_id`-t (a `next_request_id()` processz-szinten egyedi azonosítót ad).
* A hívás **aszinkron**: a runner csak továbbítja a kérést, a host nem vár választ. Capability: `bus.publish` (a meglévő `publish`/`subscribe` változatlan maradt).
* A `support` réteg `bus_request(topic, &payload, reply_topic) -> Option<String>` (JSON) és `bus_request_raw` (nyers bájtok) formában hívja.

#### Folyamat-metadata (`register_process_meta`)

A `register_process` mellé érkezett a `register_process_meta(pid, name, Option<&ProcessMeta>)`:

```rust
use kroner_plugin_api::{support, ProcessMeta};
support::register_process_meta(worker_pid, "optimizer_worker", Some(&ProcessMeta {
    label: Some("run 42 - window 3".into()),
    group: Some("run-42".into()),
}));
```

* A `Processes` panelben a `LABEL` / `GROUP` oszlopok mutatják, a szűrő mindkettőre illeszkedik (pl. `run-42` beírásával egy futás összes worker-folyamata együtt látszik).
* A `parent_plugin` mindig a regisztráló plugin neve (a host automatikusan kitölti), és unloadnál a plugin **minden regisztrált gyerekfolyamata leáll** (lásd [3.3](#33-gyerekfolyamatok-és-a-spawn-környezet-kill-fa-env-whitelist)). Újraindításkor a plugin ismét regisztrálja őket.

### 6.4 Minimális Rust plugin példa

```rust
use kroner_plugin_api::{ButtonVariant, HostApi, UiEvent, UiNode, ui_event_topic};
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicPtr, Ordering};

static HOST_API: AtomicPtr<HostApi> = AtomicPtr::new(std::ptr::null_mut());

extern "C" fn on_ui_event(
    _user_data: *mut c_void,
    _sender: *const c_char,
    _topic: *const c_char,
    payload: *const u8,
    payload_len: usize,
) {
    let bytes = unsafe { std::slice::from_raw_parts(payload, payload_len) };
    if let Ok(ev) = kroner_plugin_api::serde_json::from_slice::<UiEvent>(bytes) {
        if ev.widget_id == "btn_ping" && ev.kind == "click" {
            let api = unsafe { &*HOST_API.load(Ordering::SeqCst) };
            let sender = CString::new("my_plugin").unwrap();
            let topic = CString::new("demo.topic").unwrap();
            let msg = br#"{"msg":"clicked"}"#;
            (api.publish)(api.host_ctx, sender.as_ptr(), topic.as_ptr(), msg.as_ptr(), msg.len());
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn plugin_init(api: *const HostApi) -> i32 {
    if api.is_null() {
        return -1;
    }
    HOST_API.store(api as *mut HostApi, Ordering::SeqCst);
    let host = &*api;

    let panel_id = "my_rust_panel";
    let ev_topic = CString::new(ui_event_topic(panel_id)).unwrap();
    (host.subscribe)(host.host_ctx, ev_topic.as_ptr(), on_ui_event, std::ptr::null_mut());

    let ui = UiNode::column(vec![
        UiNode::heading("Rust Plugin Panel"),
        UiNode::button("btn_ping", "Send Ping", ButtonVariant::Primary),
    ]);
    let ui_json = CString::new(kroner_plugin_api::serde_json::to_string(&ui).unwrap()).unwrap();
    let pid_c = CString::new(panel_id).unwrap();
    let title_c = CString::new("My Rust Panel").unwrap();
    (host.render_panel)(host.host_ctx, pid_c.as_ptr(), title_c.as_ptr(), ui_json.as_ptr());

    0
}

#[no_mangle]
pub unsafe extern "C" fn plugin_shutdown() {
    // Alfolyamatok vagy háttérszálak leállítása
}
```

> **Megjegyzés a visszahívásokhoz:** A `plugin_runner` az `on_bus_event` callback meghívása előtt lemásolja a feliratkozói listát, így a callback belsejéből biztonságosan hívható `publish` és `subscribe` deadlock nélkül.

---

## 7. Plugin Fejlesztői Útmutató — Python

A Python plugin egy közönséges `.py` fájl a `plugins/` mappában. Nem igényel külső SDK csomagot: a standard `json`, `sys`, `threading` modulokkal működik `stdin`/`stdout`-on keresztül.

* **Indítás:** `python -u <script.py>` (`-u` = unbuffered stdout/stderr).
* **Kimenet (`stdout`):** Minden sor pontosan **egy** érvényes JSON objektum legyen (`\n` + `flush()`). Nem-JSON sorok figyelmeztetésként (`WARN`) naplózódnak.
* **Bemenet (`stdin`):** A feliratkozott topicok üzenetei soronkénti JSON objektumként (`type: "bus_event"`) érkeznek. Emellett a host indításkor egyszer átküldi a plugin saját konfigját is (`type: "config"`, lásd [11.1](#111-pythonipcmessage-python-stdin--stdout-json-sorok)) — `config = true` capability-vel.
* **Konfig:** a `config` üzenetben kapott dokumentumból a plugin dolgozhat (pl. `cfg["mt5"]["server"]`); a `KRONER_*` env-változós paraméterátadás helyettesítője.
* **Request/reply:** a `bus_request` üzenettel (`type: "bus_request"`, `topic`, `payload`, `reply_topic`) a host a kérést envelope-be csomagolva publikálja; a válasz a `reply_topic`-on (arra `bus_subscribe` kell) érkezik normál `bus_event`-ként. A válaszoló oldal a `payload_b64` mezőt base64-dekódolva éri el az eredeti payloadot.
* **Folyamat-metadata:** a `register_process` üzenet opcionális `metadata` mezőt is fogad: `{"pid": 123, "name": "worker", "metadata": {"label": "run 42", "group": "run-42"}}`.

### 7.1 Teljes minimális Python sablon (interaktív UI + busz)

```python
import json
import sys
import threading
import time

PANEL_ID = "my_py_panel"
EVENT_TOPIC = f"ui.event.{PANEL_ID}"

def send(msg: dict):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def render(status_text: str):
    send({
        "type": "ui_render",
        "panel_id": PANEL_ID,
        "title": "Python Modul",
        "root": {
            "type": "column",
            "children": [
                {"type": "heading", "text": "Állapot"},
                {"type": "label", "text": status_text},
                {"type": "button", "id": "refresh_btn", "text": "Frissítés", "variant": "primary"},
            ],
        },
    })

def listen():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        ev = json.loads(line)
        if ev.get("type") != "bus_event":
            continue
        if ev.get("topic") == EVENT_TOPIC:
            payload = ev.get("payload", {})
            if payload.get("widget_id") == "refresh_btn" and payload.get("kind") == "click":
                send({"type": "bus_publish", "topic": "demo.topic", "payload": {"manual": True}})
        else:
            render(f"Utolsó üzenet: {ev.get('sender')} -> {ev.get('payload')}")

def main():
    send({"type": "bus_subscribe", "topic": "demo.topic"})
    send({"type": "bus_subscribe", "topic": EVENT_TOPIC})
    render("Elindult")
    threading.Thread(target=listen, daemon=True).start()
    while True:
        time.sleep(5)

if __name__ == "__main__":
    main()
```

---

## 8. Közös Deklaratív UI-készlet (`UiNode` és `UiEvent`)

Mind a Rust (`HostApi::render_panel`), mind a Python (`ui_render`) ugyanazt a `UiNode` JSON-fát küldi a hostnak, amely a saját `ui_kit.rs` komponenseivel rajzolja ki azt. Így minden modul megjelenése egységes.

### 8.1 Elérhető `UiNode` elemek

| `type` | Mezők | Leírás / Emittált `UiEvent` |
| :--- | :--- | :--- |
| `column` | `children: [UiNode]` | Függőleges elrendezés |
| `row` | `children: [UiNode]` | Vízszintes, tördelődő elrendezés |
| `card` | `title?: string`, `children: [UiNode]` | Keretezett kártya opcionális címmel |
| `heading` | `text: string` | Szekciócím |
| `label` | `text: string`, `style?: normal \| muted \| strong \| mono \| small` | Szöveg (túl hosszú szöveg `…`-tal vágódik, hoverre látszik a teljes) |
| `badge` | `text: string`, `tone?: neutral \| accent \| success \| warning \| danger` | Színes jelvény |
| `button` | `id: string`, `text: string`, `variant?: primary \| secondary \| danger \| ghost` | Esemény: `kind: "click"` |
| `text_input` | `id: string`, `value?: string`, `hint?: string` | Esemény: `kind: "change"` (fókuszvesztés) / `"submit"` (Enter), `value: string` |
| `checkbox` | `id: string`, `label: string`, `checked?: bool` | Esemény: `kind: "toggle"`, `value: bool` |
| `select` | `id: string`, `options: [string]`, `selected?: string` | Esemény: `kind: "select"`, `value: string` |
| `slider` | `id: string`, `min: f64`, `max: f64`, `value: f64` | Esemény: `kind: "change"`, `value: f64` (elengedéskor) |
| `progress` | `value: f32 (0.0..=1.0)`, `text?: string` | Folyamatjelző sáv |
| `key_value` | `items: [[key, value]]` | Kétoszlopos kulcs-érték lista |
| `table` | `columns: [string]`, `rows: [[string]]` | Átméretezhető oszlopos táblázat |
| `code` | `text: string` | Monospace szövegblokk |
| `separator` | — | Vízszintes elválasztó vonal |
| `spacer` | `size?: f32` | Üres térköz |

### 8.2 Interakciós események (`UiEvent`)

Minden felhasználói művelet a **`ui.event.<panel_id>`** topicra kerül publikálásra `HostUI` küldővel:

```json
{
  "panel_id": "py_demo_panel",
  "widget_id": "ping",
  "kind": "click",
  "value": null
}
```

```mermaid
sequenceDiagram
    participant U as Felhasználó
    participant H as Host UI (ui_kit.rs)
    participant B as Message Bus
    participant P as Plugin (Python / Rust)

    U->>H: Kattintás / Szövegbevitel / Slider
    H->>B: publish("HostUI", "ui.event.<panel_id>", UiEvent JSON)
    B->>P: BusEvent { topic: "ui.event.<panel_id>", payload }
    P->>P: Állapot frissítése
    P->>H: ui_render / render_panel (új UiNode fa)
    H->>U: Frissített panel kirajzolása
```

---

## 9. WebView2 Panelek Használata

Ha egy plugin gazdagabb, HTML/CSS/JS alapú felületet igényel (pl. interaktív pénzügyi chartok, térképek, külső webalkalmazások):

* **Rustból:**
  ```rust
  (host.open_webview_panel)(host.host_ctx, id.as_ptr(), title.as_ptr(), html_or_url.as_ptr(), is_html);
  ```
* **Pythonból:**
  ```json
  {
    "type": "open_webview",
    "panel_id": "chart_view",
    "title": "Chart",
    "url_or_html": "https://example.com",
    "is_html": false
  }
  ```

**Technikai működés:**
* A host a `wry::WebViewBuilder::new_as_child(frame)` hívással hozza létre a WebView2 ablakot a főablak gyermekeként.
* Egy `panel_id`-hoz legfeljebb egy élő `WebView` példány jön létre; újranyitáskor/átrendezéskor megmarad az állapota, és csak a panel bezárásakor (`tab` bezárása vagy plugin `Unload`) szabadul fel.
* A méret- és pozíciószinkronizálás `100 ms`-os debounce-szal fut, és szünetel egérgomb-lenyomás alatt (átméretezés/húzás közben), így sima marad a felület.

---

## 10. Hierarchikus Al-pluginok (Rust plugin → izolált Python al-plugin)

A rendszer kulcsképessége, hogy egy **Rust plugin** domain-motorként működjön, és önmagán belül tetszőleges számú **Python al-plugint** futtasson úgy, hogy azok **kizárólag a Rust plugin saját API-ját** érjék el, a fő host rendszer `HostApi`-ját pedig soha.

```mermaid
flowchart LR
    HOST["Host Process (Message Bus + Process Monitor)"]
    RP["Rust Plugin / Execution Engine (kapja: *const HostApi)"]
    SUB1["Python Al-plugin #1 (csak sub_api)"]
    SUB2["Python Al-plugin #2 (csak sub_api)"]

    HOST <-->|"HostApi (teljes jogkör)"| RP
    RP <-->|"Szűrt sub_api (PyO3 vagy stdin/stdout)"| SUB1
    RP <-->|"Szűrt sub_api (PyO3 vagy stdin/stdout)"| SUB2
    RP -.->|"register_process(sub_pid, 'Strat-1', 'regisztrált plugin')"| HOST
```

### Megvalósítási minta (izolált worker processzként — külső fordítási függőség nélkül)

1. A Rust plugin `std::process::Command`-dal elindítja a Python al-plugint (`python -u strategy.py`), saját `stdin`/`stdout` csővel.
2. A Rust plugin **azonnal regisztrálja** az al-plugin PID-jét a hostnál:
   ```rust
   (host.register_process)(host.host_ctx, sub_pid, c_name.as_ptr(), c_parent.as_ptr());
   ```
   Így az al-plugin megjelenik a központi **Processes** táblában a Rust plugin nevével mint szülővel (`parent_plugin`), és a felhasználó onnan is leállíthatja.
3. A Python al-plugin csak a Rust plugin által definiált korlátozott JSON/IPC üzeneteket (vagy `PyO3` modult) kapja meg; a `HostApi` pointer és a fő busz `publish`/`open_webview_panel` hívásai rejtve maradnak előtte. Minden műveletet a Rust plugin validál (pl. kockázati limitek ellenőrzése), mielőtt bármit továbbengedne a fő buszra.
4. `plugin_shutdown()` esetén a Rust plugin leállítja a gyermek Python al-pluginokat és meghívja az `unregister_process`-t.

---

## 11. Protokoll Referencia (`RunnerMessage` és `PythonIpcMessage`)

### 11.1 `PythonIpcMessage` (Python `stdin` / `stdout`, JSON sorok)

| Irány | `type` | Mezők |
| :--- | :--- | :--- |
| Python → Host | `bus_publish` | `topic: string`, `payload: any (JSON)` |
| Python → Host | `bus_subscribe` | `topic: string` |
| Python → Host | `bus_request` | `topic: string`, `payload: any (JSON)`, `reply_topic: string` — a host envelope-be csomagolva publikálja; a válasz a `reply_topic`-ra érkezik |
| Python → Host | `register_process` | `pid: u32`, `name: string`, `metadata?: { label?: string, group?: string }` |
| Python → Host | `unregister_process` | `pid: u32` |
| Python → Host | `open_webview` | `panel_id: string`, `title: string`, `url_or_html: string`, `is_html: bool` |
| Python → Host | `ui_render` | `panel_id: string`, `title: string`, `root: UiNode` |
| Python → Host | `close_panel` | `panel_id: string` |
| Python → Host | `menu_item` | `item_id: string`, `label: string`, `panel_id: string` (üres is lehet) |
| Python → Host | `ui_text` | `panel_id: string`, `text: string` *(legacy)* |
| Host → Python | `bus_event` | `sender: string`, `topic: string`, `payload: any (JSON)` |
| Host → Python | `config` | `doc: any (JSON)` — a plugin parsed `<név>.config.toml`-ja, indításkor egyszer (`config` capability birtokában) |

### 11.2 `RunnerMessage` (Host ↔ `plugin_runner.exe` localhost TCP, JSON sorok)

| Irány | `type` | Mezők |
| :--- | :--- | :--- |
| Host → Runner | `load` | `path: string`, `capabilities: [string]`, `config: any (JSON)` — a plugin parsed configja (`config` capability birtokában; hiányzó fájl/nincs capability esetén `null`) |
| Host → Runner | `bus_event` | `sender: string`, `topic: string`, `payload: string (base64)` |
| Host → Runner | `shutdown` | — |
| Runner → Host | `loaded` | `code: i32` (`0` = siker) |
| Runner → Host | `publish` | `topic: string`, `payload: string (base64)` |
| Runner → Host | `subscribe` | `topic: string` |
| Runner → Host | `bus_request` | `topic: string`, `payload: string (base64)`, `reply_topic: string`, `request_id: string` — a host envelope-be csomagolva publikálja a `topic`-ra |
| Runner → Host | `register_process` | `pid: u32`, `name: string`, `metadata?: { label?: string, group?: string }` |
| Runner → Host | `unregister_process` | `pid: u32` |
| Runner → Host | `open_webview` | `panel_id: string`, `title: string`, `url_or_html: string`, `is_html: bool` |
| Runner → Host | `render_panel` | `panel_id: string`, `title: string`, `root: UiNode` |
| Runner → Host | `close_panel` | `panel_id: string` |
| Runner → Host | `menu_item` | `item_id: string`, `label: string`, `panel_id: string` |

---

## 12. Hot Reload (Phase 5)

A betöltött pluginok **forráskód-változtatás után automatikusan újratöltődnek** anélkül, hogy a hostot újra kellene indítani. A megvalósítás a `host/src/kernel/hot_reload.rs` modulban él (`notify` crate + debounce + build pipeline), a `PluginManager` vezérli frame-enként.

### 12.1 Folyamat

```mermaid
sequenceDiagram
    participant FS as Fájlrendszer
    participant W as File Watcher (notify)
    participant PM as PluginManager
    participant B as Build (bg thread)
    participant P as Régi plugin folyamat

    FS->>W: .rs / .toml / .py módosítás
    W->>PM: event (channel)
    PM->>PM: debounce (500 ms alap)
    PM->>B: cargo build / py_compile
    alt Build sikeres
        B-->>PM: artifact
        PM->>PM: staging (rollback pont)
        PM->>P: unload (session megmarad, panelek NYITVA maradnak)
        PM->>P: vár a kilépésre (max 3 s, utána kill)
        PM->>PM: új fájl telepítése + load
        PM-->>UI: "Reloaded <név>" badge (3 mp)
    else Build hiba
        B-->>PM: hiba (stderr utolsó 40 sora)
        PM-->>UI: "Error: reload failed: …" - a plugin NEM unloadolódik
    end
```

* **Rust pluginok:** a host megkeresi a plugin crate könyvtárát (a manifest mellett lévő `Cargo.toml`, vagy a workspace gyökere alatt `plugins/<név>` / `examples/<név>`), és ott futtatja a `cargo build <args>` parancsot. Az elkészült artifactot (`<workspace>/target/<profile>/<név>.dll`) csak a régi folyamat kilépése után másolja a betöltött plugin fájl helyére (Windows-on a betöltött DLL zárolva van).
* **Python pluginok:** `python -m py_compile` szintaxis-ellenőrzés, majd újraindítás. Szintaxis hiba esetén a futó plugin érintetlen marad.
* **Rollback:** az új fájlt és az előző DLLről készített mentést is staging `.tmp` fájlba teszi a host, mielőtt bármit unloadolna. Ha a telepítés közben hiba történik, az előző fájlt visszaállítja, és a plugint újratölti.
* **Panelek megmaradnak:** a reload **nem** küld `ClosePluginPanels` parancsot; az újraindult plugin ugyanazokba a `panel_id`-kba renderel, így a fülek helyben frissülnek. A mentett session (`plugins.session.json`) bejegyzés is megmarad.
* **Dupla trigger védelem:** pluginonként egyszerre egy reload futhat; a build alatt érkező további fájlesemények az aktuális állapot szerint egy későbbi reloadot indítanak.

### 12.2 Konfiguráció (`plugin.toml`)

```toml
[hot_reload]
enabled = true               # hiányzó section esetén is be van kapcsolva
debounce_ms = 500            # minimum 50
cargo_args = ["--release"]   # a cargo build extra argumentumai
watch_paths = []             # üres = az egész crate / a .py mappája
ignore_paths = ["target", ".git"]   # relatív komponensek a watch gyökérhez
```

* A `watch_paths` a crate (Rust), illetve a script mappája (Python) **relatív** útvonalai; könyvtárak rekurzívan, fájlok közvetlenül figyelnek.
* Python pluginnál alapból a saját `.py` fájlja (és ha van, a `<név>.plugin.toml` manifest) váltja ki a reloadot.
* Rust pluginnál alapból a `.rs` és `.toml` fájlok triggereznek a crate könyvtárában.
* Figyelmeztetés a logba kerül, ha egy Rust pluginhoz nem található crate (pl. deployolt DLL manifest nélkül) — az ilyen plugin nincs watcholva.

### 12.3 Busz topicok és UI

| Topic | Irány | Payload |
| :--- | :--- | :--- |
| `plugin.reload` | plugin → host | `{"path": "..."}` — manuális reload kérés |
| `plugin.autoreload` | plugin → host | `{"enabled": bool}` — globális kapcsoló |

A `plugin.registry` snapshot kiegészült: `auto_reload` (globális állapot) és loaded soronként `reloading` (folyamatban lévő reload). A **Plugins** panel fejlécén az **Auto Reload** checkbox (toggle esemény → `plugin.autoreload`), a betöltett pluginok sorában a **Reload** gomb (kattintás → `plugin.reload`). Sikeres reload után a sor 3 mp-ig `Reloaded` jelvényt mutat, a panel fejlécén pedig a `Reloaded <név>` státuszbadge jelenik meg; build hiba esetén piros `Error: reload failed: …` badge, és a plugin fut tovább.
