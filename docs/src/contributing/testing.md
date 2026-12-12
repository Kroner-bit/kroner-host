# Tesztelés

## Teszt szintek

| Szint | Hol | Futás |
|---|---|---|
| Unit | minden crate `#[cfg(test)]` moduljaiban | `cargo test -p <crate>` |
| Protokoll | `plugin_api` (serialization round-trip, OpenAPI) | `cargo test -p kroner_plugin_api` |
| Kernel | `host` (layout, session, permissions, hot_reload, services, docs_server) | `cargo test -p host` |
| Runner | `plugin_runner` (protokoll-váltás, capability guard) | `cargo test -p kroner_plugin_runner` |
| End-to-end (kézi) | host futtatással | lásd a checklistát lent |

## Futtatás

```powershell
cargo test --workspace          # mind
cargo test -p host              # csak a kernel
cargo test -p kroner_plugin_api --features openapi   # OpenAPI sémák
```

## Hostoldali kulcstesztek

* `permissions::*` — manifest olvasás, deny by default, IPC/runner
  capability-leképezés.
* `session::*` — session round-trip, legacy formátumok.
* `layout::*` — munkaterület átnevezés és visszaállítás.
* `hot_reload::*` — watcher event → plugin map, staging/rollback,
  konfiguráció.
* `services::*` — snapshot sorosítás, kill kérés a buszon.
* `docs_server::*` — OpenAPI spec + HTTP végpontok end-to-end.

## Kézi E2E checklist

* [ ] `cargo build --workspace` + `sync_plugins.ps1` után a host elindul.
* [ ] A beépített 5 panelplugin betölt és megnyílik.
* [ ] **F1–F4** váltás, átnevezés, reset (`workspaces.bin` törlés).
* [ ] Unload/Kill a Processes panelen; nincs árva folyamat.
* [ ] Hot reload: kód módosítás → `Reloaded` badge, panel megmarad.
* [ ] Swagger UI: `http://127.0.0.1:7741/docs/api` betölt és a `UiNode`
      séma látható.
* [ ] `mdbook build docs` 0 hibával befejeződik.

## Dokumentáció tesztelése

```bash
cd docs
mdbook build          # 0 hiba
mdbook test           # Rust kódblokkok (ha doctest van bennük)
```

CI-ben a lychee link checker `--offline` módban ellenőrzi a generált
HTML-t.
