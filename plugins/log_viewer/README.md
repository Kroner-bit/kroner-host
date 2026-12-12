# log_viewer

Logs panel plugin for the Kroner Host. Replaces the host's built-in Logs tab.

- **Live feed**: subscribes to the `log.line` bus topic (the kernel forwards
  every formatted log line) and tails it in a virtualized, colour-coded view.
- **Filter**: case-insensitive text filter, plus a "Debug / trace" toggle.
- **Export**: writes the currently visible lines to
  `logs/export-<unix_seconds>.log` next to the host executable.
- **Open file**: opens the raw log file (`logs/kroner-host.log`) in the default
  editor.
- **Clear view**: empties the in-memory buffer (the log file is untouched).

The panel id is `log_viewer_panel`; its "Logs" entry is registered in the
host's Window menu.
