# Első plugin

Ez a fejezet az első futó pluginig vezet — Rust és Python változatban.
A leggyorsabb út a **cookiecutter sablon**:

```bash
pip install cookiecutter
cookiecutter https://github.com/Kroner-bit/kroner-host --directory templates/cookiecutter-kroner-plugin
```

A varázsló plugin-nevet, típust (rust/python) és alap capability-ket kér,
majd egy azonnal futtatható vázat generál. Az alábbiak kézzel megmutatják,
mi és miért van a generált fájlokban.

## Python plugin (leggyorsabb)

1. Hozz létre egy mappát a host `plugins/` mappájában:
   `plugins/hello/plugin.py` + `plugins/hello/plugin.toml`.
2. A manifest:

```toml
name = "hello"
version = "0.1.0"
description = "My first plugin"

[capabilities]
bus_publish = ["demo.topic"]
bus_subscribe = ["demo.topic", "ui.event.hello_panel"]

[ui]
default_panel = "Hello"
```

3. A szkript (teljes működő plugin):

```python
import json, sys, threading, time

PANEL_ID = "hello_panel"
EVENT_TOPIC = f"ui.event.{PANEL_ID}"

def send(msg):  # egy sor = egy JSON objektum
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def render(status):
    send({"type": "ui_render", "panel_id": PANEL_ID, "title": "Hello",
          "root": {"type": "column", "children": [
              {"type": "heading", "text": "Első plugin"},
              {"type": "label", "text": status},
              {"type": "button", "id": "btn", "text": "Ping", "variant": "primary"},
          ]}})

def listen():
    for line in sys.stdin:
        ev = json.loads(line)
        if ev.get("type") == "bus_event" and ev.get("topic") == EVENT_TOPIC:
            p = ev.get("payload", {})
            if p.get("widget_id") == "btn" and p.get("kind") == "click":
                send({"type": "bus_publish", "topic": "demo.topic",
                      "payload": {"ping": True}})

send({"type": "bus_subscribe", "topic": "demo.topic"})
send({"type": "bus_subscribe", "topic": EVENT_TOPIC})
render("Elindult")
threading.Thread(target=listen, daemon=True).start()
while True:
    time.sleep(5)
```

4. Indítsd el a hostot (vagy **Load** a Plugins panelen) — megnyílik a
   „Hello” panel. Kattintás után a **Message Bus** panelen látod a
   `demo.topic` üzenetet.

## Rust plugin

1. A manifest és a crate:

```toml
# Cargo.toml
[package]
name = "hello"
version = "0.1.0"
edition = "2021"

[lib]
crate-type = ["cdylib"]

[dependencies]
kroner_plugin_api = "1.2"
```

2. A plugin forrása — ajánlott a beépített **`support`** réteget használni,
   ami biztonságos, string-alapú wrappereket ad a C-ABI fölé:

```rust
// src/lib.rs
use kroner_plugin_api::{support, ButtonVariant, UiEvent, UiNode};

#[no_mangle]
pub unsafe extern "C" fn plugin_init(api: *const kroner_plugin_api::HostApi) -> i32 {
    if !support::init(api) {
        return -1;
    }

    // Feliratkozás a saját panel eseményeire
    support::subscribe(&kroner_plugin_api::ui_event_topic("hello_panel"), on_event, std::ptr::null_mut());

    // Panel renderelése
    let ui = UiNode::column(vec![
        UiNode::heading("Első plugin"),
        UiNode::button("btn", "Ping", ButtonVariant::Primary),
    ]);
    support::render("hello_panel", "Hello", &ui);
    0
}

extern "C" fn on_event(_ud: *mut std::ffi::c_void, _sender: *const std::ffi::c_char,
                       _topic: *const std::ffi::c_char, payload: *const u8, len: usize) {
    if let Some(ev) = support::decode_event(support::event_payload(payload, len).as_slice()) {
        if ev.widget_id == "btn" && ev.kind == "click" {
            support::publish("demo.topic", &serde_json::json!({"ping": true}));
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn plugin_shutdown() {}
```

3. `cargo build --release` → a `target/release/hello.dll`-t másold a
   `plugins/` mappába (a manifesttel: `hello.plugin.toml`), és a host
   betölti.

## Mit köszönhet a plugin a hostnak?

* **Bus pub/sub** — `publish` / `subscribe`
* **Panel render** — `render_panel` (UiNode JSON) vagy `open_webview_panel`
* **Menü** — `register_menu_item` a Window menübe
* **Alfolyamat** — `register_process` / `unregister_process`
* **Képesség-lekérdezés** — `has_capability`

A részletek a következő fejezetekben: [Rust plugin](rust-plugin.md),
[Python plugin](python-plugin.md).
