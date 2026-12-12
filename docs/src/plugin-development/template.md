# Cookiecutter sablon

A `templates/cookiecutter-kroner-plugin` sablon egy futtatható plugin vázat
generál percek alatt.

## Használat

```bash
pip install cookiecutter

# Lokálisan (workspace-ből):
cookiecutter templates/cookiecutter-kroner-plugin

# Közvetlenül a repóból:
cookiecutter https://github.com/Kroner-bit/kroner-host --directory templates/cookiecutter-kroner-plugin
```

## Kérdezett változók

| Változó | Alapérték | Jelentés |
|---|---|---|
| `plugin_name` | `my_plugin` | a plugin neve (fájlnév, busz-owner név) |
| `plugin_version` | `0.1.0` | SemVer verzió |
| `description` | — | egy soros leírás |
| `author`, `license` | — | manifest mezők |
| `plugin_type` | `rust` / `python` | melyik váz készüljön |
| `default_panel_title` | `My Plugin` | panel alapcím |
| `panel_id` | `my_plugin_panel` | panel azonosító (esemény-topic is) |
| `topics_publish` | `demo.topic` | `bus_publish` capability tartalma |
| `topics_subscribe` | `demo.topic` | `bus_subscribe` capability tartalma |
| `webview` | `n` | `webview` capability kérése |
| `menu_item` | `n` | `menu.item` capability kérése |
| `process_spawn` | `n` | `process.spawn` capability kérése |

## Generált fájlok

```text
my_plugin/
├── README.md         # build + betöltési útmutató
├── plugin.toml       # manifest (capabilities + hot_reload)
├── Cargo.toml        # (rust) cdylib crate a plugin_api dependencyvel
├── src/lib.rs        # (rust) plugin_init / plugin_shutdown + support réteg
└── plugin.py         # (python) JSON IPC sablon stdin/stdout-ra
```

A generált manifestben a `[hot_reload]` section bekapcsolva van, így
forráskód-változtatásra a host maga buildel és újrabetölt.

## A sablon karbantartása

* A `cookiecutter.json` a változók alapértékei.
* A `{{cookiecutter.plugin_name}}/` mappában minden fájl Jinja-sablon:
  a `{% if cookiecutter.plugin_type == "rust" %}` blokkok típusonként
  választanak tartalmat.
* A sablon módosítását a generált kimenet buildje ellenőrzi (CI: lásd
  [Release folyamat](../contributing/release-process.md)).
