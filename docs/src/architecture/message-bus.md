# Üzenetbusz

A **Message Bus** a rendszer gerince: minden modul — host kernel, panel-
pluginek, felhasználói pluginek — topic-alapú pub/sub-en kommunikál.

## Működés

* **Publish:** bármely modul küldhet tetszőleges bájtsorozatot (`Vec<u8>`)
  egy topicra, küldőnévvel (a plugin fájlneve, a host szemszögéből
  `HostUI`). A payload általában JSON, de nem kötelező.
* **Subscribe:** a modul egy `Sender<BusEvent>` csatornát regisztrál
  topikra; a busz minden egyező üzenetet áttol rá.
* **Wildcard:** a `"*"` topicra feliratkozva *minden* üzenet megfigyelhető
  (így él a `bus_inspector` Message Bus panel is).
* **Attribution:** a kernel minden üzenetet a küldő pluginjának tulajdonít
  (`host_ctx`); a `HostApi::publish` sender paramétere információs.

## Forgalmi statisztika

A busz `(sender, topic)` páronként exponenciális mozgóátlaggal
(`RATE_TAU = 2.0` s) becslést tart a `msg/s` és `bytes/s` értékekre — ha egy
plugin leáll, a mutatók fokozatosan nullára csengenek le.

* A **Bus Graph** (`bus_graph` plugin, rajzolás: `ui_kit/src/bus_graph.rs`)
  három oszlopban (PUBLISHERS → TOPICS → SUBSCRIBERS) jeleníti meg a
  topológiát, barycenter-rendezéssel a keresztezések minimalizálására
  (≤ 400 él esetén, 6 kör).
* A 20 KB/s (`HEAVY_BYTES_PER_SEC`) feletti élek narancssárgák; a host
  saját élei 60 s tétlenség (`HOST_EDGE_IDLE_TTL`) után eltűnnek.

## Kernel szolgáltatások a buszon

A `services.rs` `ServiceHub`-ja háttérszálon, 1 másodperces
snapshot-intervallummal üzemelteti a kernel API-t:

| Topic | Irány | Payload / szerep |
|---|---|---|
| `log.line` | kernel → `*` | naplósor (`LogLine`) a Logs panelnek |
| `process.snapshot` | kernel → `*` | `ProcessSnapshot` a Processes panelnek |
| `process.kill` | plugin → kernel | PID leállítása |
| `plugin.registry` | kernel → `*` | `PluginRegistry` (available + loaded) |
| `plugin.load` | plugin → kernel | plugin betöltése |
| `plugin.unload` | plugin → kernel | plugin eltávolítása |
| `plugin.refresh` | plugin → kernel | plugin mappa újraszkennelése |
| `plugin.reload` | plugin → kernel | manuális hot reload kérés |
| `plugin.autoreload` | plugin → kernel | globális auto reload kapcsoló |
| `bus.snapshot` | kernel → `*` | `BusSnapshotMsg` a Bus Graphnak |
| `host.status` | kernel → `*` | általános host státusz |
| `ui.event.<panel_id>` | host → `*` | panelinterakció (`UiEvent`) |
| `ui.menu` | host → `*` | plugin menü kattintás (`MenuEvent`) |

## UI események

Minden panelinterakció (`UiEvent`) a `ui.event.<panel_id>` topicra kerül,
`HostUI` küldővel. A plugin feliratkozik a saját topicjára és JSON-ként
olvassa az eseményt. Részletes séma:
[UiEvent referencia](../api-reference/ui-events.md).
