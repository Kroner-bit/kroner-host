# process_explorer

Process Monitor plugin for the Kroner Host. Replaces the built-in Processes
tab.

- Subscribes to the kernel's `process.snapshot` topic (published once per
  second while a plugin listens) and renders the process table.
- **Filter**: case-insensitive name/parent filter.
- **Kill** sends a `process.kill` request to the kernel.
- **Unload** sends a `plugin.unload` request for plugin processes (proper
  shutdown + cleanup, unlike a hard kill).
- In-process DLL metrics ("in-process" / "shared") come through as the
  kernel reports them; the host kernel's own row has no action.

Panel id: `process_explorer_panel`; "Processes" entry in the Window menu.
