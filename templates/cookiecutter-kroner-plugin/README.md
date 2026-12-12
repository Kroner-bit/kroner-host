# Kroner Host plugin template

Cookiecutter sablon: percd Google-szinten induló Kroner Host plugin.

## Használat

```bash
pip install cookiecutter
cookiecutter gh:Kroner-bit/kroner-host --directory templates/cookiecutter-kroner-plugin
# vagy lokálisan:
cookiecutter templates/cookiecutter-kroner-plugin
```

A varázsló bekéri a nevet, típust (rust/python) és alapértelmezett capability-ket,
majd legenerál egy futtatható vázat:

```text
my_plugin/
├── README.md
├── plugin.toml                  # manifest (capabilities + hot_reload)
├── [rust] Cargo.toml
├── [rust] src/lib.rs            # plugin_init / plugin_shutdown váz
└── [python] plugin.py           # JSON IPC sablon stdin/stdout-ra
```

A generált plugin azonnal betölthető a hostba: másold a `plugins/` mappába
(README az utasításokat tartalmazza), és a host plugin sessionje felveszi.
