# Telepítés és build

## Előfeltételek

* **Rust toolchain** — `cargo` és `rustc`, edition 2021 (stable).
* **Windows WebView2 Runtime** — Windows 10/11-en általában elő van telepítve.
  A `WebView2Loader.dll`-t a build automatikusan a `target/...` mappába teszi.
* **Python 3** *(opcionális)* — csak Python pluginekhez: `python`, `py -3`
  vagy `python3` legyen működőképes a `PATH`-ban. A host induláskor
  próbafuttatással ellenőrzi az értelmezőt, így kiszűri a Microsoft Store
  üres `python.exe` stubját.
* **mdbook** *(opcionális)* — a dokumentáció buildeléséhez:
  `cargo install mdbook`.

## Build

```powershell
# Teljes workspace fordítása (debug)
cargo build --workspace

# Release build (éles teljesítményhez ajánlott)
cargo build --workspace --release

# Tesztek
cargo test --workspace
```

## Futtatás

```powershell
# Pluginok átmásolása a target mappába (a beépített 5 panelplugin)
powershell -ExecutionPolicy Bypass -File scripts\sync_plugins.ps1

.\target\debug\host.exe
```

> **Első indítás:** ha még nincs `plugins.session.json`, a host minden
> megtalált plugint automatikusan betölt — a friss telepítés azonnal
> működő panelekkel indul.

## Szükséges futásidejű fájlstruktúra

```text
app_dir/
├── host.exe              # Főalkalmazás
├── plugin_runner.exe     # KÖTELEZŐ a host mellett (Rust DLL-ekhez)
├── WebView2Loader.dll    # Build automatikusan másolja
├── logs/
│   └── kroner-host.log    # Automatikusan létrejövő naplófájl
├── workspaces.bin        # Dock elrendezés (futás közben jön létre)
├── plugins.session.json  # Betöltött pluginek + capability-k (futás közben)
└── plugins/              # Ide kerülnek a .dll / .so / .py pluginok
```

## Dokumentáció buildelése

```bash
cd docs
mdbook build      # kimenet: docs/book/
mdbook serve      # élő nézet: http://localhost:3000
```

## Verifikáció

* A **Logs** panel vagy a `logs\kroner-host.log` mutatja a betöltést;
  Swagger UI: `http://127.0.0.1:7741/docs/api`.
* Ha a `plugin_runner.exe` nem található, a host hibát logol — mindig
  `cargo build --workspace`-tel buildelj, ne csak a `host` crate-et.
