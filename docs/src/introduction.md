# Kroner Host

> Mikrokerneles asztali munkakeretrendszer: dockolható egui UI, központi
> üzenetbusz, folyamat-izolált Rust és Python pluginek.

A **Kroner Host** egy moduláris Rust alkalmazás. A fő program (`host`) egymagában
csak infrastruktúra: dock rendszer, üzenetbusz, folyamatfigyelő és logolás.
Minden panel és minden domain-logika **plugin**, amely saját operációs
rendszer-folyamatban fut — egy Rust DLL (a `plugin_runner` izolált
folyamatában) vagy egy Python szkript (JSON IPC-n).

## A könyv felépítése

| Rész | Kinek | Mit tartalmaz |
|------|-------|---------------|
| **Kezdetek** | mindenkinek | telepítés, build, első futtatás |
| **Architektúra** | felhasználók, fejlesztők | mikrokernel, busz, izoláció, biztonság |
| **Felhasználói kézikönyv** | felhasználók | a beépített panelek napi használata |
| **Plugin fejlesztés** | fejlesztők | Rust és Python plugin készítése végigvezetve |
| **API referencia** | fejlesztők | `HostApi` vtable, protokollok, UiNode séma, OpenAPI |
| **Üzemeltetés** | DevOps / support | deployment, konfiguráció, hibaelhárítás |
| **Közreműködés** | kontribútorok | kódstílus, tesztelés, release folyamat |

## Gyors linkek

* Beépített OpenAPI/Swagger referencia: `http://127.0.0.1:7741/docs/api` a
  futó hostban (részletek: [OpenAPI / Swagger](api-reference/openapi.md)).
* Összefoglaló régi dokumentáció: [DOCUMENTATION.md](https://github.com/Kroner-bit/kroner-host/blob/main/DOCUMENTATION.md).
* Rustdoc a crate-ekhez: `cargo doc --workspace --no-deps`.

## Keresés

A jobb felső kereső a teljes könyvre működik (és magyar kifejezésekre is,
pl. „hot reload”, „capability”, „üzenetbusz”).
