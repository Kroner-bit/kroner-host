# plugin_manager_ui

Plugin Manager UI plugin for the Kroner Host. Replaces the built-in Plugins
tab.

- Subscribes to the kernel's `plugin.registry` snapshot (published once per
  second while a plugin listens) and to `host.status` messages.
- **Available** table: every loadable file in the plugin folder, with Load
  buttons (and Loaded / Starting badges for running plugins).
- **Loaded** table: running plugins with their pid and subscribed topics,
  with Unload buttons.
- **Autostart**: the plugin paths saved in the host's session file.
- **Refresh** rescans the plugin folder.

All actions go through the kernel's request topics: `plugin.load`,
`plugin.unload` and `plugin.refresh`.

Panel id: `plugin_manager_panel`; "Plugins" entry in the Window menu.
