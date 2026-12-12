# OpenAPI / Swagger

A host **beágyazott Swagger UI-val** szolgálja ki a plugin protokoll
OpenAPI 3.0 specifikációját. Mivel a hostnak nincs REST felülete, a spec a
**payload sémákat** dokumentálja: `UiNode`, `UiEvent`, `MenuItem`,
`MenuEvent`, `RunnerMessage`, `PythonIpcMessage`, `Capability` és
segéd-típusok (`RichRow`, `LogLine`, `BusEdge`, `TextStyle`, `Tone`,
`ButtonVariant`).

## Használat

A futó hosttal:

```
http://127.0.0.1:7741/docs/api            ← Swagger UI
http://127.0.0.1:7741/docs/api/openapi.json  ← OpenAPI 3.0 spec
```

* A szerver csak `127.0.0.1`-en hallgat (nincs hálózati expozíció).
* Port: alapértelmezett `7741`, felülírás a `KRONER_DOCS_PORT` környezeti
  változóval. Ha a port foglalt, a host ephemeral portra esik vissza és
  a tényleges URL a logban látszik.
* A Swagger UI assetek (`swagger-ui-dist` 5.36.0) **a binaryba vannak
  építve** — nincs szükség internetkapcsolatra.
* Az akadálymentesítés hibánál a host figyelmeztetve fut tovább
  (a docs szerver opcionális szolgáltatás).

## Implementáció

| Réteg | Hol | Mit csinál |
|---|---|---|
| Sémák | `plugin_api` (`openapi` feature) | `utoipa::ToSchema` derive-k a wire típusokon; `ApiDoc` + `openapi_json()` |
| Spec regisztráció | `plugin_api/src/openapi.rs` | `#[derive(OpenApi)]` — info, components, tags |
| Szerver | `host/src/kernel/docs_server.rs` | std-only HTTP szerver (`TcpListener`), vendored assetek |
| Wiring | `host/src/main.rs` | `kernel::docs_server::spawn()` a boot során |

A host `Cargo.toml`-ja így engedélyezi:

```toml
kroner_plugin_api = { version = "1.1.0", path = "../plugin_api", features = ["openapi"] }
```

A pluginok anélkül buildelnek, hogy az `utoipa` függőségük lenne: az
`openapi` feature opcionális a `plugin_api`-ben.

## SemVer az API-ban

* A spec `info.version` mezője (`1.0.0`) a *dokumentáció* verziója;
  maga a protokoll a `kroner_plugin_api` crate verzióját követi
  (jelenleg `1.2`).
* A `tags`-ek tematikusan csoportosítanak: `ui`, `bus`, `runner`,
  `python-ipc`, `security`.

## Saját spec-export (CI / codegen)

```rust
use kroner_plugin_api::openapi_json;

fn main() {
    let json = openapi_json();
    std::fs::write("openapi.json", serde_json::to_vec_pretty(&json).unwrap()).unwrap();
}
```

## Tesztek

* `plugin_api`: a spec tartalmazza a wire típusokat és a SemVer-t
  (`spec_contains_the_wire_types`, `spec_is_semver_versioned`).
* `host`: a szerver HTTP-s végpontjai end-to-end tesztekkel
  (`server_serves_swagger_ui_and_spec_over_http` — index, spec,
  assetek, 404).
