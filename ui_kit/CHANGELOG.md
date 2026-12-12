# Changelog

All notable changes to `kroner_ui_kit` are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/) and the
project adheres to [Semantic Versioning](https://semver.org/).

## [1.1.0] - 2026-12-08

### Added
- `render_plugin_ui` now renders the new plugin_api 1.1 nodes:
  - `RichTable` - table rows with action buttons (clicks reported as events),
  - `LogView` - virtualized, colour-coded, stick-to-bottom log view,
  - `BusGraph` - three-column bus graph canvas with crossing-minimised
    column ordering (moved here from the Kroner Host so plugins can draw it).
- `fmt_bytes` / `fmt_rate` helpers (public, used by plugins showing rates).

## [1.0.0] - 2026-12-08

First stable, published release. Extracted from the Kroner Host
(`host/src/ui_kit.rs`) into a standalone crate so hosts and plugins can share
the same look.

### Added
- `color` module: project palette and dark-mode role aliases.
- `apply_theme`: app-wide dark egui style (square corners, hairline borders,
  compact spacing, custom text styles).
- `dock_style`: matching `egui_dock` styling behind the default `dock`
  feature.
- Components: `page_header`, `card`, `card_with_actions`, `text`,
  `paragraph`, `badge`, `type_chip`, `button`, `banner`, `empty_state`,
  `key_value`, `data_table`, `code_block`.
- Plugin panel renderer: `render_plugin_ui` + `PanelState`, which draws a
  `kroner_plugin_api::UiNode` tree and collects `kroner_plugin_api::UiEvent`s.
