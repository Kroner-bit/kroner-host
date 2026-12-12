# Logolás

A `host/src/kernel/logging.rs` három célba ír egyszerre, nem-blokkoló
módon (`tracing_appender::non_blocking`):

1. **Fájl:** `logs\kroner-host.log` a `host.exe` mellett (append).
2. **stdout:** terminálból indítva.
3. **Logs panel:** a `log_viewer` plugin a kernel `log.line` topicját
   figyeli.

## Részletesség

```powershell
# Alapértelmezett
.\target\debug\host.exe

# Maximális diagnosztika (minden trace esemény)
$env:RUST_LOG="trace"; .\target\debug\host.exe

# Csak a host debug, a WebView könyvtárak halkítása
$env:RUST_LOG="debug,wry=warn,webview2=warn"; .\target\debug\host.exe
```

A `tracing` `env-filter` szintaxisát követi: `cél=szint` párok
vesszővel, `RUST_LOG` környezeti változóval.

## Stabilitási védelem

* **QuickEdit tiltás:** a konzol QuickEdit módja letiltásra kerül; az
  összes `stdout` írás háttérszálon fut — egy véletlen egérkijelölés a
  konzolban soha nem fagyasztja meg a grafikus felületet.
* **Nem-blokkoló csatorna:** a naplóíró szál lassulása nem lassítja a
  hostot; túlcsordulásnál a rendszer eldobja a legrégebbi sort (vagy
  nyomás jelzést logol).

## Fontos események, amiket a host logol

* plugin betöltés/előindítás (path, PID, capability-k),
* busz-események (`trace` szinttől),
* folyamat-események (regisztráció, kill),
* WebView2 létrehozás és méret-szinkronizálás,
* hot reload: build indítás, artifact swap, hiba (stderr utolsó 40 sora),
* capability megtagadás: `EPERM: capability denied` (plugin, capability),
* pánik: teljes backtrace.

## Watchdog

* **UI Watchdog:** 2 másodpercenkénti frame-számláló-ellenőrzés; ≥ 4 s
  elakadásnál `ERROR: Watchdog: UI THREAD STALLED`.
* **Frame mérés:** `> 150 ms` frame → `WARN: Slow UI frame`;
  `> 1000 ms` gap → `WARN: Frame gap`.

## Hostoldali logforrások a docs szerverhez

A Swagger UI (`http://127.0.0.1:7741/docs/api`) indítási címe az
`info` szintű logban látszik; a docs szerver kérései `debug` szinten
logolódnak.
