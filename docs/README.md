# Kroner Host — mdBook dokumentáció

## Build

```bash
cargo install mdbook           # egyszer
cargo install mdbook-pdf       # opcionális: PDF export (headless Chrome kell)

cd docs
mdbook build                   # kimenet: docs/book/html/ (+ docs/book/pdf/)
mdbook serve --open            # élő nézet
```

* **Nyelv:** magyar. **Forrás:** `src/` (a `SUMMARY.md` a tartalomjegyzék).
* **Téma:** `theme/custom.css`, beállítások: `book.toml`.
* **PDF:** az `[output.pdf]` backend (`optional = true`); ha az `mdbook-pdf`
  nincs telepítve, a build figyelmeztetés nélkül kihagyja.
* **Link check:** CI-ben lychee (`.github/workflows/docs.yml`); a
  GitHub Pages deploy és a PDF artifact is ott fut.

## Felépítés

| Mappa | Tartalom |
|---|---|
| `src/architecture/` | mikrokernel, plugin-modell, busz, dock, biztonság |
| `src/user-guide/` | a beépített panelek használata |
| `src/plugin-development/` | Rust/Python plugin útmutató, UiNode, capability, hot reload, cookiecutter |
| `src/api-reference/` | HostApi vtable, UiNode/UiEvent séma, protokollok, OpenAPI |
| `src/operations/` | deployment, konfiguráció, logolás, hibaelhárítás, teljesítmény |
| `src/contributing/` | kódstílus, tesztelés, release, biztonság |
| `plugin.toml.schema.json` | a plugin manifest JSON Schema-ja |
