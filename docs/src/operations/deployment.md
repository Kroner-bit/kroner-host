# Deployment

## Release build

```powershell
cargo build --workspace --release
powershell -ExecutionPolicy Bypass -File scripts\sync_plugins.ps1 -ProfileKind release
```

A `scripts/sync_plugins.ps1` az 5 beépített panelplugin DLL-jét és
manifestjét (`<név>.plugin.toml` néven) a target mappa `plugins/`
mappájába másolja.

## Deploy csomag

```text
kroner-host/
├── host.exe
├── plugin_runner.exe        # KÖTELEZŐ a host mellett
├── WebView2Loader.dll
├── plugins/
│   ├── log_viewer.dll + log_viewer.plugin.toml
│   ├── process_explorer.dll + ...
│   ├── bus_inspector.dll + ...
│   ├── plugin_manager_ui.dll + ...
│   └── bus_graph.dll + ...
└── (futás közben: logs/, workspaces.bin, plugins.session.json)
```

* **Windows job object:** a host bezárása leállítja az összes plugin
  folyamatot — nincs árva `plugin_runner.exe` vagy `python`.
* **Első indítás** minden plugin mappában: manifest nélküli plugin is
  betölt, de minden védett hívása megtagadódik — mindig mellékeld a
  manifestet.
* **Frissítés:** a `workspaces.bin` és a `plugins.session.json` megtartása
  megőrzi a felhasználó elrendezését és betöltött pluginjait.

## Környezeti változók

| Változó | Jelentés |
|---|---|
| `RUST_LOG` | napló-részletesség (default `info,host=debug`) |
| `KRONER_DOCS_PORT` | Swagger UI port (default `7741`) |

## Dokumentáció telepítése (GitHub Pages)

A `.github/workflows/docs.yml` minden `main`-re pushnál:

1. `mdbook build docs` → `docs/book/`
2. lychee link check (offline, HTML linkek)
3. deploy GitHub Pages-re (`actions/deploy-pages`)
4. PDF build (`mdbook-pdf`) → artifact `kroner-host-documentation-pdf`

A `.github/workflows/rustdoc.yml` a `cargo doc --workspace` kimenetet
is Pages-re teszi (bejáró oldal a `kroner_plugin_api` crate-re).
