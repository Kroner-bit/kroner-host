# {{cookiecutter.plugin_name}} — Kroner Host plugin

{{cookiecutter.description}}

- Plugin típus: **{{cookiecutter.plugin_type}}**
- Panel: `{{cookiecutter.panel_id}}` — "{{cookiecutter.default_panel_title}}"
- Publish topicok: `{{cookiecutter.topics_publish}}`
- Subscribe topicok: `{{cookiecutter.topics_subscribe}}`

## Betöltés a hostba

1. Építsd a plugint:
{% if cookiecutter.plugin_type == "rust" %}

```bash
cargo build --release
# Az artifact: target/release/{{cookiecutter.plugin_name}}.dll (Windows) / .so (Linux)
```{% else %}

Python plugin: nincs build lépés.{% endif %}

2. Másold (Rust: a DLL-lel együtt) a host `plugins/` mappájába a `plugin.toml`
manifesttel együtt.
3. Indítsd el a hostot — a plugin session (`plugins.session.json`) automatikusan
felveszi, vagy a **Plugins** panel **Load** gombjával töltsd be kézzel.

## Fejlesztés és hot reload

A `[hot_reload]` section a manifestben bekapcsolva van; forráskód-változtatásra
a host maga buildel és újratölti a plugint. Részletek a projekt
**docs/** mappájában, a "Plugin fejlesztés / Hot Reload" fejezetben.
