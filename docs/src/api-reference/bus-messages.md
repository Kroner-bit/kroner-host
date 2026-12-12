# Busz üzenetek

A busz payloadja bármilyen bájtsorozat lehet; a rendszer tagjai
közösségi konvenció szerint JSON-t használnak. Ez a fejezet a
**kernel és a beépített pluginek** által használt topicokat dokumentálja.

## Kernel szolgáltatás-topicok

| Topic | Küldő | Payload (JSON) |
|---|---|---|
| `log.line` | Host Kernel | `{"text": .., "tone": "info\|warning\|error\|success"}` |
| `process.snapshot` | Host Kernel | `ProcessSnapshot` — sorok: PID, name, parent, CPU%, RAM, status |
| `process.kill` | `process_explorer` | kill kérés (PID) |
| `plugin.registry` | Host Kernel | `PluginRegistry` — available + loaded lista (PID, capability-k, `reloading`, `auto_reload`) |
| `plugin.load` | `plugin_manager_ui` | betöltési kérés (path) |
| `plugin.unload` | `plugin_manager_ui` | eltávolítási kérés (path) |
| `plugin.refresh` | `plugin_manager_ui` | plugin mappa újraszkennelés |
| `plugin.reload` | `plugin_manager_ui` | `{"path": ..}` — manuális hot reload |
| `plugin.autoreload` | `plugin_manager_ui` | `{"enabled": bool}` |
| `bus.snapshot` | Host Kernel | `BusSnapshotMsg` — élek `(sender, topic, msg/s, bytes/s)` + feliratkozások |
| `host.status` | Host Kernel | általános státusz (boot idő, verzió) |

## UI- és menü-topicok

| Topic | Küldő | Payload |
|---|---|---|
| `ui.event.<panel_id>` | HostUI | `UiEvent` — lásd [UiEvent](ui-events.md) |
| `ui.menu` | HostUI | `MenuEvent {"owner", "item_id"}` |

WebView panel nyitása nem busz-topic, hanem közvetlen API-hívás: a plugin
manifestjében `webview = true` capability kell, majd a Rust C-API
`support::open_webview(panel_id, title, url_or_html, is_html)` (Python
pluginnál az `open_webview` IPC üzenet).

## Konvenciók

* **Küldőnév** = a plugin fájlneve (a host attribuál); a kézi küldés
  `HostUI` küldővel megy.
* **Wildcard:** a `"*"` topicra feliratkozva minden üzenet látható.
* **JSON vagy nem?** A payload szabad bájt; a beépített panelek
  formátum-jelvénnyel jelzik a JSON-érvényességet. Minden *beépített*
  topic JSON-t vár (kivéve a nyers bájt payloadok engedélyezett
  felhasználói topicjait).
* **Skálázás:** a kernelek snapshotjai 1 másodperces intervallummal
  frissülnek; a panel pluginek mindig teljes snapshotot kapnak (nincs
  delta), az EMA sebességeket a busz számolja.

A gépi sémák az OpenAPI specben elérhetők
(`/docs/api/openapi.json`).
