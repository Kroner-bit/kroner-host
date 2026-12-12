//! OpenAPI 3.0 specification of the Kroner Host plugin protocol.
//!
//! The host has no REST endpoints: every interaction runs over the message
//! bus and the runner/Python IPC lines, so this specification documents the
//! **payload schemas** of the protocol messages (`UiNode`, `UiEvent`,
//! `RunnerMessage`, `PythonIpcMessage`, `Capability`, ...) instead of HTTP
//! paths. The host serves the generated spec at `/docs/api/openapi.json`
//! next to an embedded Swagger UI (see `host/src/kernel/docs_server.rs`).

use utoipa::OpenApi;

/// The root OpenAPI document. Build it with [`ApiDoc::openapi`] or take a
/// ready-serialized JSON value from [`openapi_json`].
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Kroner Host Plugin API",
        version = "1.0.0",
        description = "Plugin protocol schemas for the Kroner Host.\n\n
The host has no REST surface: communication is topic-based pub/sub. This
document lists the schema of every payload crossing the wire:

* **Bus payloads** - `UiEvent` (published by the host as
  `ui.event.<panel_id>`), `MenuEvent` (`ui.menu`).
* **Runner protocol** - `RunnerMessage` (host <-> plugin_runner, JSON lines
  over localhost TCP).
* **Python IPC** - `PythonIpcMessage` (JSON lines over stdin/stdout of
  `python -u`).
* **UI trees** - `UiNode` (the declarative panel definition, embedded in
  both protocols).

Capabilities (`Capability`) are granted per plugin from its `plugin.toml`
manifest, deny by default.",
        contact(
            name = "Kroner Host contributors",
            url = "https://github.com/Kroner-bit/kroner-host"
        ),
        license(name = "MIT OR Apache-2.0", url = "https://spdx.org/licenses/MIT")
    ),
    components(schemas(
        // UI tree + events
        crate::UiNode,
        crate::UiEvent,
        crate::TextStyle,
        crate::Tone,
        crate::ButtonVariant,
        crate::RichAction,
        crate::RichRow,
        crate::LogLine,
        crate::BusEdge,
        // Menu
        crate::MenuItem,
        crate::MenuEvent,
        // Runner protocol
        crate::RunnerMessage,
        // Python IPC
        crate::PythonIpcMessage,
        // Permissions
        crate::Capability,
    )),
    tags(
        (name = "ui", description = "Declarative UI trees (UiNode) and their interaction events (UiEvent)"),
        (name = "bus", description = "Message bus payload schemas"),
        (name = "runner", description = "Host <-> plugin_runner TCP protocol"),
        (name = "python-ipc", description = "Host <-> Python plugin stdin/stdout protocol"),
        (name = "security", description = "Capability-based permissions"),
    )
)]
pub struct ApiDoc;

/// Returns the OpenAPI document serialized as a JSON value, ready to serve
/// as `/docs/api/openapi.json`.
pub fn openapi_json() -> serde_json::Value {
    serde_json::to_value(ApiDoc::openapi()).unwrap_or_else(|_| serde_json::Value::Object(
        serde_json::Map::new(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_contains_the_wire_types() {
        let json = openapi_json();
        let schemas = json["components"]["schemas"].as_object().expect("schemas");
        for name in [
            "UiNode",
            "UiEvent",
            "RunnerMessage",
            "PythonIpcMessage",
            "Capability",
            "MenuItem",
            "BusEdge",
        ] {
            assert!(schemas.contains_key(name), "missing schema: {name}");
        }
    }

    #[test]
    fn spec_is_semver_versioned() {
        let json = openapi_json();
        assert_eq!(json["openapi"].as_str().expect("openapi version"), "3.0.3");
        assert_eq!(json["info"]["version"].as_str().expect("info version"), "1.0.0");
    }
}
