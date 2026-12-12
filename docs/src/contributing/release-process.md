# Release folyamat

## Verziózás

* Minden publikált crate (`kroner_plugin_api`, `kroner_ui_kit`,
  `kroner_plugin_runner`) **SemVer**-t követ és `CHANGELOG.md`-et vezet.
* A `plugin_api` protokoll-változások additívak: új vtable mező a struktúra
  végére, új IPC üzenet új `type` taggel, új UiNode változat.
* A `Cargo.toml` `[package] version` és a `[dependencies]` tartományok
  frissítése a release PR része.

## Release checklist

1. [ ] `cargo test --workspace` zöld.
2. [ ] `cargo doc --workspace --no-deps` figyelmeztetés nélkül.
3. [ ] `CHANGELOG.md` minden érintett crate-ben frissítve.
4. [ ] A `docs/` (mdBook) új részekkel/frissítésekkel — a book build CI-ben
       zöld.
5. [ ] A `plugin.toml.schema.json` frissítve, ha a manifest új mezőt kapott.
6. [ ] OpenAPI spec (`info.version`) szinkronban a protokoll-verzióval.
7. [ ] Tag: `git tag -a v<verzió> -m "..."` + push.
8. [ ] GitHub Release: automatikusan generált changelog + a
       `kroner-host-documentation-pdf` artifact csatolása.

## CI pipeline-ok

| Workflow | Mikor | Mit csinál |
|---|---|---|
| `.github/workflows/docs.yml` | push `docs/**`, `plugin_api/**`, ... | mdbook build, lychee link check, GitHub Pages deploy, PDF artifact |
| `.github/workflows/rustdoc.yml` | push a kernel crate-ekhez | `cargo doc` → GitHub Pages (rustdoc) |

## A cookiecutter sablon karbantartása

* A sablon módosítása után generálj egy minta plugint lokálisan, és
  buildeld (Rust) / futtasd (Python), hogy a váz élő maradjon.
* A sablon README-jét szinkronban tartsd a változó-listával.

## Közzététel crates.io-ra

```bash
cd plugin_api
cargo publish            # vagy --dry-run először
```

* A `kroner_plugin_api` `include` mezője csak a `src/**`, README,
  CHANGELOG és LICENSE fájlokat csomagolja — a sémák már a binaryban
  vannak (`openapi` feature), nincs extra asset.
