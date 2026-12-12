# Telepítés

## Rendszerkövetelmények

* Windows 10/11 (WebView2 Runtime-ból származó WebView panelekhez), Linux
  esetén a natív UI működik, a WebView2 panelek helyett a platform
  webview-ja.
* Rust alkalmazásként: semmit nem kell telepíteni futtatáshoz, ha
  release build áll rendelkezésre.

## Első futtatás

1. Másold a futtatható fájlokat egy mappába
   (`host.exe`, `plugin_runner.exe`, `WebView2Loader.dll`).
2. A pluginokat tedd a `plugins/` mappába (a host első indításkor
   létrehozza; ha nincs `plugins.session.json`, mindet automatikusan
   betölt).
3. Indítsd el a `host.exe`-t. A négy munkaterület (`F1`–`F4`) azonnal
   használható.

## Naplófájlok

* `logs\kroner-host.log` a `host.exe` mellett (hozzáfűzve, törlés nélkül) —
  a Logs panel **Open file** gombja is ide nyit.
* A dokumentációs szerver címe a log elején látszik:
  `http://127.0.0.1:7741/docs/api`.

## Első lépések a pluginokkal

* A **Plugins** panelen (F2) látod az elérhető (Available) és betöltött
  (Loaded) pluginokat, **Load** / **Unload** gombokkal.
* A **Message Bus** panelen (F3) kézzel publikálhatsz bármely topicra —
  pl. `demo.topic`-ra `{"msg": "hello"}` payloadtal.
* A **Processes** panelen látod minden plugin folyamatának CPU/RAM értékét
  és állíthatod le (Unload/Kill).
