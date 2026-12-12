# Naplók (Logs)

A Logs panel (`log_viewer` plugin) a kernel `log.line` topicját figyeli:
minden naplósor valós időben, színezve jelenik meg.

* **Kapacitás:** legfeljebb `2000` sor a memóriában (virtualizált nézet,
  csak a látható sorok rajzolódnak).
* **Szűrés:** szabad szavas keresőmező (`Filter…`), `Debug / trace`
  kapcsoló a legsúlyosabb szinteknél.
* **Open file:** megnyitja a `logs\kroner-host.log` fájlt az alapértelmezett
  szerkesztőben (hozzáfűzve, törlés nélkül — futás szerint gyűlik).
* **Export:** a jelenlegi nézet exportálása `logs\export-<időbélyeg>.log`
  fájlba.
* **Clear view:** csak a nézetet üríti, a fájl érintetlen marad.

## Naplózás működése

A host három célba ír egyszerre, nem-blokkoló módon
(`tracing_appender::non_blocking`):

1. **Fájl:** `logs\kroner-host.log` a `host.exe` mellett.
2. **stdout:** terminálból indítva látható.
3. **Logs panel:** a `log.line` busz-topikon.

> **Windows stabilitási védelem:** a host letiltja a konzol *QuickEdit*
> módját, és az összes `stdout` írást háttérszálon végzi, hogy egy
> véletlen egérkijelölés a konzolban ne fagyasztassa meg a grafikus
> felületet.

## Részletesség (`RUST_LOG`)

```powershell
# Alapértelmezett: info + host debug
.\target\debug\host.exe

# Maximális diagnosztika
$env:RUST_LOG="trace"; .\target\debug\host.exe

# WebView könyvtárak halkítása
$env:RUST_LOG="debug,wry=warn,webview2=warn"; .\target\debug\host.exe
```

## Watchdog és pánik-kezelés

* **UI Watchdog:** 2 másodpercenként ellenőrzi a frame számlálót;
  ≥ 4 másodperces elakadásnál `ERROR` bejegyzés
  (`Watchdog: UI THREAD STALLED`).
* **Frame időmérés:** `> 150 ms` frame-nél `WARN` (`Slow UI frame`),
  `> 1000 ms` frame-gap-nél `WARN`.
* **Pánik Hook:** bármely szál pánikja teljes backtrace-szel kerül a
  logfájlba (és a Logs panelre), mielőtt a folyamat leállna.
