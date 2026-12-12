# Hibaelhárítás

| Hiba / tünet | Ok | Megoldás |
|---|---|---|
| `plugin_runner.exe not found` | csak a `host` crate lett buildelve | futtasd a `cargo build --workspace`-et, és tartsd a `plugin_runner.exe`-t a `host.exe` mellett |
| `No working Python interpreter found` | nincs Python a PATH-ban, vagy a Microsoft Store stub aktív | telepítsd a Python 3-at (PATH-ba véve), vagy kapcsold ki a Windows *App execution aliases* alatt a `python.exe` stubot |
| `EPERM: capability denied` (plugin, capability) | manifest `[capabilities]` szekció hiányzik/üres vagy nem tartalmazza a kért jogot | add hozzá a manifestben; hot reload után él |
| A `bus_inspector` **Publish** fülén publikálj tetszőleges topicra és payloaddal |
| A WebView2 panel eltűnik húzás közben | tudatos villódzásgátló | lebegő ablaknál és ablakmozgatás közben a gyermek WebView2 elrejtőzik, elengedéskor visszatér |
| „Waiting for plugin…” a tabban | a plugin session-ből visszaállt, de még nem indult el | várd meg a betöltést, vagy **Load** a Plugins panelen |
| Hot reload nem indul | a plugin crate nem található (deployolt DLL manifest nélkül) | a log `WARN`-t ír; a plugin nincs watcholva — helyezd a crate-et a manifest mellé |
| `Error: reload failed: …` badge | build hiba (pl. fordítási hiba a pluginban) | javítsd a kódot; a plugin fut tovább és újra próbálkozik a következő módosításnál |
| Swagger UI nem elérhető | a port foglalt, vagy a host régebbi build | ellenőrizd a logban az URL-t; `KRONER_DOCS_PORT`-tal másik port; legfrissebb build |
| A host „not responding” pár másodpercig | OS-szintű UIA/AV shell kiterjesztés | az AccessKit szándékosan ki van kapcsolva; a watchdog logolja az elakadást — `RUST_LOG=debug` a részletekhez |

## Diagnosztikai sorrend

1. **Logs panel / `logs\kroner-host.log`** — `RUST_LOG=debug`-dal újraindítva.
2. **Processes panel** — él a plugin folyamata? A `Parent` oszlop mutatja,
   melyik pluginhoz tartozik.
3. **Message Bus panel** — wildcard (`*`) feliratkozással él a topic
   forgalma.
4. **Swagger UI** — a protokoll sémái / a várt payload formátum.
5. **Session reset** — `plugins.session.json` törlése (autostart),
   `workspaces.bin` törlése (layout).

## Amikor hibát jelentesz

Csatold a `logs\kroner-host.log` utolsó 100 sorát, az OS és a Python
verziót, valamint a plugin manifestet — lásd
[Közreműködés / Tesztelés](../contributing/testing.md).
