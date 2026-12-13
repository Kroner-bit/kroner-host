use std::ffi::c_char;

pub use serde_json;

mod capability;
pub use capability::{Capability, ALL_CAPABILITIES};

/// OpenAPI 3.0 schema generation for the plugin wire types
/// (Swagger UI at `/docs/api` in the host). Optional: enabled by the
/// `openapi` cargo feature, which the host turns on.
#[cfg(feature = "openapi")]
pub mod openapi;
#[cfg(feature = "openapi")]
pub use openapi::{openapi_json, ApiDoc};

/// C-ABI compatible host API passed to native Rust plugins on initialization.
/// Each plugin receives its own instance: `host_ctx` identifies the plugin,
/// so every panel, subscription and process it creates is attributed to it.
#[repr(C)]
pub struct HostApi {
    pub host_ctx: *mut std::ffi::c_void,

    /// Publish a message to a topic on the central message bus.
    pub publish: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        sender: *const c_char,
        topic: *const c_char,
        payload: *const u8,
        payload_len: usize,
    ),

    /// Subscribe a callback to a topic on the central message bus.
    pub subscribe: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        topic: *const c_char,
        callback: extern "C" fn(
            user_data: *mut std::ffi::c_void,
            sender: *const c_char,
            topic: *const c_char,
            payload: *const u8,
            payload_len: usize,
        ),
        user_data: *mut std::ffi::c_void,
    ),

    /// Register a spawned process in the host's Process Monitor.
    pub register_process: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        pid: u32,
        name: *const c_char,
        parent_plugin: *const c_char,
    ),

    /// Unregister a process from the host's Process Monitor.
    pub unregister_process: extern "C" fn(ctx: *mut std::ffi::c_void, pid: u32),

    /// Request a WebView2 panel to be opened in the host's dock.
    pub open_webview_panel: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        panel_id: *const c_char,
        title: *const c_char,
        url_or_html: *const c_char,
        is_html: bool,
    ),

    /// Create or update a native panel built from the shared UI kit.
    /// `ui_json` is a JSON-serialized [`UiNode`] tree. User interaction is
    /// published on the bus topic returned by [`ui_event_topic`].
    pub render_panel: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        panel_id: *const c_char,
        title: *const c_char,
        ui_json: *const c_char,
    ),

    /// Close a panel (native or WebView) previously opened by this plugin.
    pub close_panel: extern "C" fn(ctx: *mut std::ffi::c_void, panel_id: *const c_char),

    /// Add an entry to the host's Window menu. On click the host focuses
    /// `panel_id` if given, and publishes a click event on [`MENU_TOPIC`].
    pub register_menu_item: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        item_id: *const c_char,
        label: *const c_char,
        panel_id: *const c_char,
    ),

    /// Returns true when this plugin holds the capability named by
    /// `capability` (the string form of a [`Capability`], e.g. `"webview"`).
    /// The host denies every API call whose capability is missing, so plugins
    /// can use this to degrade gracefully instead of failing.
    pub has_capability: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        capability: *const c_char,
    ) -> bool,

    /// Register a spawned process with optional structured metadata
    /// (`label` / `group`, JSON-serialised [`ProcessMeta`] or NULL).
    /// The host attributes the process to this plugin and shows the metadata
    /// in the Process Monitor. Requires the `process.spawn` capability.
    ///
    /// Appended after the original fields: plugins compiled against an older
    /// `plugin_api` only ever touch the prefix they know, so the layout stays
    /// ABI-compatible in both directions (the runner always ships together
    /// with the `plugin_api` version it was built from).
    pub register_process_meta: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        pid: u32,
        name: *const c_char,
        parent_plugin: *const c_char,
        metadata_json: *const c_char,
    ),

    /// Read a value from the plugin's own config file
    /// (`plugins/<name>.config.toml`). Requires the `config` capability.
    ///
    /// `key` is a dotted TOML path (`""` = the whole document, `"mt5.server"`
    /// = the value at `[mt5] server = ...`). The JSON-serialised value is
    /// written to `buf` (at most `buf_len` bytes).
    ///
    /// Return value:
    /// * `buf == NULL` or `buf_len == 0`: the number of bytes the value needs
    ///   (call again with a buffer of that size), `0` when the key is missing
    ///   or the capability is denied;
    /// * `buf_len` too small: the number of bytes needed (nothing is written);
    /// * success: the number of bytes written.
    pub get_config: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        key: *const c_char,
        buf: *mut u8,
        buf_len: usize,
    ) -> usize,

    /// Publish a request on `topic` and ask for the reply on `reply_topic`.
    /// The host wraps `payload` into a bus request envelope (see
    /// [`encode_bus_request`]) and publishes it on `topic` on this plugin's
    /// behalf; the reply is a normal publish on `reply_topic`, which the
    /// plugin should `subscribe` to as well. Asynchronous: the call returns
    /// immediately, no reply is awaited. Requires the `bus.publish`
    /// capability; `request_id` is an opaque correlation id the plugin
    /// generates (e.g. [`next_request_id`]) and receives back when
    /// unwrapping requests.
    pub bus_request: extern "C" fn(
        ctx: *mut std::ffi::c_void,
        topic: *const c_char,
        payload: *const u8,
        payload_len: usize,
        reply_topic: *const c_char,
        request_id: *const c_char,
    ),
}

/// Entry point signature that every native Rust plugin DLL/SO must export as `plugin_init`.
pub type PluginInitFn = unsafe extern "C" fn(api: *const HostApi) -> i32;

/// Optional shutdown entry point exported as `plugin_shutdown`.
/// Called right before the plugin library is unloaded.
pub type PluginShutdownFn = unsafe extern "C" fn();

// ---------------------------------------------------------------------------
// Shared UI kit
// ---------------------------------------------------------------------------

/// Prefix of the bus topics carrying UI interaction events.
pub const UI_EVENT_TOPIC_PREFIX: &str = "ui.event.";

/// Bus topic of plugin menu clicks. Payload: `{"owner": .., "item_id": ..}`.
pub const MENU_TOPIC: &str = "ui.menu";

/// Optional structured metadata of a registered process (see
/// [`HostApi::register_process_meta`]). Both fields are optional and free
/// text; the Process Monitor shows and filters on them.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProcessMeta {
    /// Free-form label, e.g. `"run 42 - window 3"` or `"phase: ingest"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Grouping key, e.g. the run id or `"optimizer"`. Processes of the same
    /// group can be filtered together in the Process Monitor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

impl ProcessMeta {
    /// Metadata with only a label.
    pub fn label(label: impl Into<String>) -> Self {
        Self {
            label: Some(label.into()),
            group: None,
        }
    }

    /// Metadata with only a group key.
    pub fn group(group: impl Into<String>) -> Self {
        Self {
            label: None,
            group: Some(group.into()),
        }
    }

    /// Serialises the metadata to JSON (or `None` when there is nothing to
    /// send). Used by the [`HostApi::register_process_meta`] wrapper.
    pub fn to_json(&self) -> Option<String> {
        if self.label.is_none() && self.group.is_none() {
            return None;
        }
        serde_json::to_string(self).ok()
    }
}

// ---------------------------------------------------------------------------
// Bus request / reply (bus.request)
// ---------------------------------------------------------------------------

/// Request/reply over the existing publish/subscribe bus.
///
/// `bus_request(topic, payload, reply_topic)` publishes an envelope on
/// `topic`; the responder (who subscribed to `topic` as usual) unwraps it
/// with [`decode_bus_request`], does its work and publishes the reply as a
/// normal message on `reply_to`. The plain pubsub semantics are unchanged:
/// non-envelope payloads keep flowing as before, and responders that do not
/// care about requests keep working.
///
/// The envelope payload is JSON: `{"reply_to": .., "request_id": ..,
/// "payload_b64": ..}` (the original bytes base64-encoded, so any payload
/// works). `request_id` lets a requester that fires several concurrent
/// requests match replies if the responder echoes it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BusRequestEnvelope {
    /// Topic the reply should be published on.
    pub reply_to: String,
    /// Opaque correlation id generated by the requester.
    pub request_id: String,
    /// The original request payload, base64-encoded.
    pub payload_b64: String,
}

/// A decoded bus request, as the responder sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct BusRequest {
    /// Topic the reply should be published on.
    pub reply_to: String,
    /// Opaque correlation id generated by the requester.
    pub request_id: String,
    /// The original request payload bytes.
    pub payload: Vec<u8>,
}

/// Builds the envelope payload a `bus_request` publishes on the request
/// topic. Used by the host (which owns the envelope format) when it turns a
/// `BusRequest` runner/IPC message into a bus publish.
pub fn encode_bus_request(reply_to: &str, request_id: &str, payload: &[u8]) -> Vec<u8> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let envelope = BusRequestEnvelope {
        reply_to: reply_to.to_string(),
        request_id: request_id.to_string(),
        payload_b64: STANDARD.encode(payload),
    };
    serde_json::to_vec(&envelope).unwrap_or_default()
}

/// Unwraps a bus payload published by [`encode_bus_request`]. Returns `None`
/// for ordinary (non-envelope) payloads, so responders can simply try this
/// and fall back to their legacy parsing.
pub fn decode_bus_request(bytes: &[u8]) -> Option<BusRequest> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let envelope: BusRequestEnvelope = serde_json::from_slice(bytes).ok()?;
    let payload = STANDARD.decode(envelope.payload_b64).ok()?;
    Some(BusRequest {
        reply_to: envelope.reply_to,
        request_id: envelope.request_id,
        payload,
    })
}

/// Process-unique request id for [`encode_bus_request`] (monotonic counter
/// plus the current time, so ids from restarted processes never collide).
pub fn next_request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    format!("req-{nanos:016x}-{n:04x}")
}

/// A menu entry a plugin adds to the host's Window menu.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MenuItem {
    pub item_id: String,
    pub label: String,
    /// Panel to focus when the entry is clicked (may be empty).
    #[serde(default)]
    pub panel_id: Option<String>,
}

/// Click on a plugin menu entry, published on [`MENU_TOPIC`].
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MenuEvent {
    pub owner: String,
    pub item_id: String,
}

/// Bus topic on which interaction events of `panel_id` are published.
pub fn ui_event_topic(panel_id: &str) -> String {
    format!("{UI_EVENT_TOPIC_PREFIX}{panel_id}")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    #[default]
    Normal,
    Muted,
    Strong,
    Mono,
    Small,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ButtonVariant {
    Primary,
    #[default]
    Secondary,
    Danger,
    Ghost,
}

/// Declarative UI tree. The host renders it with the same components it
/// uses for its own panels, so every window in the app looks consistent.
/// Interactive nodes carry an `id`; interactions are reported as [`UiEvent`]s.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiNode {
    /// Children stacked vertically.
    Column {
        #[serde(default)]
        children: Vec<UiNode>,
    },
    /// Children laid out horizontally, wrapping to the next line when needed.
    Row {
        #[serde(default)]
        children: Vec<UiNode>,
    },
    /// Bordered surface with an optional title.
    Card {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Heading {
        text: String,
    },
    Label {
        text: String,
        #[serde(default)]
        style: TextStyle,
    },
    Badge {
        text: String,
        #[serde(default)]
        tone: Tone,
    },
    /// Emits `click`.
    Button {
        id: String,
        text: String,
        #[serde(default)]
        variant: ButtonVariant,
    },
    /// Emits `change` (on focus loss) and `submit` (on Enter) with the text.
    TextInput {
        id: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        hint: String,
    },
    /// Emits `toggle` with a bool.
    Checkbox {
        id: String,
        label: String,
        #[serde(default)]
        checked: bool,
    },
    /// Emits `select` with the chosen option.
    Select {
        id: String,
        options: Vec<String>,
        #[serde(default)]
        selected: Option<String>,
    },
    /// Emits `change` with a number once the user releases the handle.
    Slider {
        id: String,
        min: f64,
        max: f64,
        value: f64,
    },
    /// Progress bar, `value` in 0.0..=1.0.
    Progress {
        value: f32,
        #[serde(default)]
        text: Option<String>,
    },
    /// Two-column key/value list.
    KeyValue {
        items: Vec<(String, String)>,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// Monospace block for logs / raw data.
    Code {
        text: String,
    },
    /// Interactive table: like [`UiNode::Table`], but rows may carry action
    /// buttons and a stable row key. Clicking an action button emits a `click`
    /// event whose `widget_id` is the action id and whose `value` is the row
    /// `key` (or the row index when no key was given).
    RichTable {
        columns: Vec<String>,
        rows: Vec<RichRow>,
    },
    /// Virtualized, colour-coded log view. Stick-to-bottom, only the visible
    /// lines are drawn, so large buffers stay smooth.
    LogView {
        lines: Vec<LogLine>,
    },
    /// Three-column bus graph (publishers -> topics -> subscribers), drawn
    /// with plain egui painting. Column order minimises crossing links.
    BusGraph {
        edges: Vec<BusEdge>,
        /// (subscriber, topic) pairs.
        #[serde(default)]
        subscriptions: Vec<(String, String)>,
    },
    Separator,
    Spacer {
        #[serde(default)]
        size: Option<f32>,
    },
}

/// One action button inside a [`RichRow`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RichAction {
    /// Widget id of the emitted `click` event.
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub variant: ButtonVariant,
}

/// One row of a [`UiNode::RichTable`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RichRow {
    /// Plain text cells, one per column.
    pub cells: Vec<String>,
    /// Action buttons shown at the end of the row.
    #[serde(default)]
    pub actions: Vec<RichAction>,
    /// Stable row identifier delivered in click events. Without it the row
    /// index is delivered instead.
    #[serde(default)]
    pub key: Option<String>,
}

/// One colour-classified line of a [`UiNode::LogView`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LogLine {
    pub text: String,
    #[serde(default)]
    pub tone: Tone,
}

/// One traffic edge of a [`UiNode::BusGraph`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct BusEdge {
    pub sender: String,
    pub topic: String,
    pub messages: u64,
    pub bytes: u64,
    pub msgs_per_sec: f64,
    pub bytes_per_sec: f64,
}

impl UiNode {
    pub fn column(children: Vec<UiNode>) -> Self {
        Self::Column { children }
    }
    pub fn row(children: Vec<UiNode>) -> Self {
        Self::Row { children }
    }
    pub fn card(title: impl Into<String>, children: Vec<UiNode>) -> Self {
        Self::Card {
            title: Some(title.into()),
            children,
        }
    }
    pub fn heading(text: impl Into<String>) -> Self {
        Self::Heading { text: text.into() }
    }
    pub fn label(text: impl Into<String>) -> Self {
        Self::Label {
            text: text.into(),
            style: TextStyle::Normal,
        }
    }
    pub fn muted(text: impl Into<String>) -> Self {
        Self::Label {
            text: text.into(),
            style: TextStyle::Muted,
        }
    }
    /// A [`UiNode::Label`] with an explicit [`TextStyle`].
    pub fn styled(text: impl Into<String>, style: TextStyle) -> Self {
        Self::Label {
            text: text.into(),
            style,
        }
    }
    pub fn badge(text: impl Into<String>, tone: Tone) -> Self {
        Self::Badge {
            text: text.into(),
            tone,
        }
    }
    pub fn button(id: impl Into<String>, text: impl Into<String>, variant: ButtonVariant) -> Self {
        Self::Button {
            id: id.into(),
            text: text.into(),
            variant,
        }
    }
    pub fn text_input(id: impl Into<String>, value: impl Into<String>, hint: impl Into<String>) -> Self {
        Self::TextInput {
            id: id.into(),
            value: value.into(),
            hint: hint.into(),
        }
    }
    pub fn key_value(items: Vec<(String, String)>) -> Self {
        Self::KeyValue { items }
    }
    pub fn code(text: impl Into<String>) -> Self {
        Self::Code { text: text.into() }
    }
    /// Interactive table. `rows` are `(cells, key, actions)` tuples.
    pub fn rich_table(columns: Vec<String>, rows: Vec<RichRow>) -> Self {
        Self::RichTable { columns, rows }
    }
    pub fn log_view(lines: Vec<LogLine>) -> Self {
        Self::LogView { lines }
    }
    pub fn bus_graph(edges: Vec<BusEdge>, subscriptions: Vec<(String, String)>) -> Self {
        Self::BusGraph { edges, subscriptions }
    }
}

impl RichRow {
    /// A row with cells and a stable key, without action buttons.
    pub fn new(cells: Vec<String>, key: impl Into<String>) -> Self {
        Self {
            cells,
            actions: Vec::new(),
            key: Some(key.into()),
        }
    }
    /// A row with cells, a stable key and action buttons.
    pub fn with_actions(
        cells: Vec<String>,
        key: impl Into<String>,
        actions: Vec<RichAction>,
    ) -> Self {
        Self {
            cells,
            actions,
            key: Some(key.into()),
        }
    }
    pub fn action(id: impl Into<String>, label: impl Into<String>, variant: ButtonVariant) -> RichAction {
        RichAction {
            id: id.into(),
            label: label.into(),
            variant,
        }
    }
}

impl LogLine {
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

impl BusEdge {
    pub fn new(
        sender: impl Into<String>,
        topic: impl Into<String>,
        messages: u64,
        bytes: u64,
        msgs_per_sec: f64,
        bytes_per_sec: f64,
    ) -> Self {
        Self {
            sender: sender.into(),
            topic: topic.into(),
            messages,
            bytes,
            msgs_per_sec,
            bytes_per_sec,
        }
    }
}

/// User interaction with a plugin panel, published as JSON on
/// [`ui_event_topic`]`(panel_id)`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UiEvent {
    pub panel_id: String,
    pub widget_id: String,
    /// `click`, `change`, `submit`, `toggle` or `select`.
    pub kind: String,
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub value: serde_json::Value,
}

// ---------------------------------------------------------------------------
// Python IPC
// ---------------------------------------------------------------------------

/// JSON-RPC / stdin-stdout message format for standalone Python plugins.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PythonIpcMessage {
    BusPublish {
        topic: String,
        #[cfg_attr(feature = "openapi", schema(value_type = Object))]
        payload: serde_json::Value,
    },
    BusSubscribe {
        topic: String,
    },
    /// Publish a request on `topic` and ask for the reply on `reply_topic`.
    /// The host wraps `payload` into a bus request envelope (see
    /// [`encode_bus_request`]); the reply itself is a normal publish on
    /// `reply_topic`, which the plugin should `bus_subscribe` to as well.
    /// Requires the `bus.publish` capability.
    BusRequest {
        topic: String,
        #[cfg_attr(feature = "openapi", schema(value_type = Object))]
        payload: serde_json::Value,
        reply_topic: String,
    },
    BusEvent {
        sender: String,
        topic: String,
        #[cfg_attr(feature = "openapi", schema(value_type = Object))]
        payload: serde_json::Value,
    },
    RegisterProcess {
        pid: u32,
        name: String,
        /// Optional structured metadata shown in the Process Monitor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        metadata: Option<ProcessMeta>,
    },
    UnregisterProcess {
        pid: u32,
    },
    OpenWebview {
        panel_id: String,
        title: String,
        url_or_html: String,
        is_html: bool,
    },
    /// Create or update a native panel from a [`UiNode`] tree.
    UiRender {
        panel_id: String,
        title: String,
        root: UiNode,
    },
    /// Close a panel opened by this plugin.
    ClosePanel {
        panel_id: String,
    },
    /// Add an entry to the host's Window menu.
    MenuItem {
        item_id: String,
        label: String,
        #[serde(default)]
        panel_id: String,
    },
    /// Legacy: plain text panel (rendered as a code block).
    UiText {
        panel_id: String,
        text: String,
    },
    /// Host → plugin, sent once right after the plugin process starts: the
    /// plugin's parsed `plugins/<name>.config.toml` as JSON. Only sent when
    /// the plugin holds the `config` capability; absent (or `null`) doc means
    /// no config file. The Python side should store this snapshot; it is not
    /// refreshed while the plugin runs.
    Config {
        #[cfg_attr(feature = "openapi", schema(value_type = Object))]
        doc: serde_json::Value,
    },
}

// ---------------------------------------------------------------------------
// Runner protocol (host <-> plugin_runner process)
// ---------------------------------------------------------------------------

/// Encodes raw bus payload bytes for the JSON protocol.
pub fn encode_payload(bytes: &[u8]) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    STANDARD.encode(bytes)
}

/// Decodes a payload produced by [`encode_payload`]; invalid input gives empty bytes.
pub fn decode_payload(text: &str) -> Vec<u8> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    STANDARD.decode(text).unwrap_or_default()
}

/// Messages between the host and a `plugin_runner` process. Each message is
/// one JSON object per line over a localhost TCP connection. A Rust plugin
/// never shares a process with the host: the runner loads the DLL and
/// forwards its C API calls as these messages.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunnerMessage {
    // host -> runner
    /// Load the plugin DLL at `path` and call its `plugin_init`.
    /// `capabilities` are the capabilities the host granted to this plugin
    /// (parsed from its `plugin.toml`); a missing capability denies the
    /// matching `HostApi` calls (deny by default). `config` is the plugin's
    /// parsed `plugins/<name>.config.toml` as JSON (null when missing or when
    /// the `config` capability is not granted) — `get_config` reads it
    /// locally, without a host round-trip.
    Load {
        path: String,
        #[serde(default)]
        capabilities: Vec<Capability>,
        #[serde(default)]
        config: serde_json::Value,
    },
    /// A bus event on a topic this plugin subscribed to.
    BusEvent {
        sender: String,
        topic: String,
        payload: String,
    },
    /// Call `plugin_shutdown` and exit.
    Shutdown,

    // runner -> host
    /// Result of `plugin_init` (0 = success).
    Loaded { code: i32 },
    Publish { topic: String, payload: String },
    Subscribe { topic: String },
    /// Publish a bus request envelope on `topic` (the reply goes to
    /// `reply_topic`, a topic the plugin subscribes to separately).
    /// Requires the `bus.publish` capability.
    BusRequest {
        topic: String,
        /// Raw request payload, base64-encoded (see [`encode_payload`]).
        payload: String,
        reply_topic: String,
        /// Correlation id generated by the plugin (see [`next_request_id`]).
        request_id: String,
    },
    RegisterProcess {
        pid: u32,
        name: String,
        /// Optional structured metadata shown in the Process Monitor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        metadata: Option<ProcessMeta>,
    },
    UnregisterProcess { pid: u32 },
    OpenWebview {
        panel_id: String,
        title: String,
        url_or_html: String,
        is_html: bool,
    },
    RenderPanel {
        panel_id: String,
        title: String,
        root: UiNode,
    },
    ClosePanel { panel_id: String },
    MenuItem {
        item_id: String,
        label: String,
        panel_id: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_table_round_trip() {
        let node = UiNode::rich_table(
            vec!["PID".into(), "NAME".into(), "".into()],
            vec![RichRow::with_actions(
                vec!["123".into(), "Rust: demo".into()],
                "123",
                vec![RichRow::action("kill", "Kill", ButtonVariant::Danger)],
            )],
        );
        let json = serde_json::to_string(&node).unwrap();
        assert_eq!(json, "{\"type\":\"rich_table\",\"columns\":[\"PID\",\"NAME\",\"\"],\"rows\":[{\"cells\":[\"123\",\"Rust: demo\"],\"actions\":[{\"id\":\"kill\",\"label\":\"Kill\",\"variant\":\"danger\"}],\"key\":\"123\"}]}");
        let back: UiNode = serde_json::from_str(&json).unwrap();
        assert_eq!(back, node);
    }

    #[test]
    fn log_view_and_bus_graph_round_trip() {
        let log = UiNode::log_view(vec![LogLine::new("started", Tone::Success)]);
        let back: UiNode = serde_json::from_str(&serde_json::to_string(&log).unwrap()).unwrap();
        assert_eq!(back, log);

        let graph = UiNode::bus_graph(
            vec![BusEdge::new("a", "t", 3, 30, 1.0, 10.0)],
            vec![("b".into(), "t".into())],
        );
        let back: UiNode = serde_json::from_str(&serde_json::to_string(&graph).unwrap()).unwrap();
        assert_eq!(back, graph);
    }

    #[test]
    fn process_meta_serialises_only_filled_fields() {
        assert_eq!(
            serde_json::to_string(&ProcessMeta::label("run 42")).unwrap(),
            r#"{"label":"run 42"}"#
        );
        assert_eq!(
            serde_json::to_string(&ProcessMeta::group("optimizer")).unwrap(),
            r#"{"group":"optimizer"}"#
        );
        let both = ProcessMeta {
            label: Some("phase: ingest".into()),
            group: Some("run-42".into()),
        };
        assert_eq!(
            serde_json::to_string(&both).unwrap(),
            r#"{"label":"phase: ingest","group":"run-42"}"#
        );
        // Old readers (no metadata field) and new readers both parse.
        let back: Option<ProcessMeta> = serde_json::from_str(r#"{"label":"x"}"#).unwrap();
        assert_eq!(back, Some(ProcessMeta::label("x")));
        // Empty metadata serialises to nothing (no API call needed).
        assert_eq!(ProcessMeta::default().to_json(), None);
    }

    #[test]
    fn bus_request_envelope_round_trip() {
        let payload = br#"{"run_id": 42, "params": [1, 2, 3]}"#;
        let bytes = encode_bus_request("catalog.reply", "req-1", payload);
        let req = decode_bus_request(&bytes).expect("envelope must decode");
        assert_eq!(req.reply_to, "catalog.reply");
        assert_eq!(req.request_id, "req-1");
        assert_eq!(req.payload, payload.to_vec());

        // Binary payloads survive the base64 detour too.
        let binary: Vec<u8> = (0..=255u8).collect();
        let req = decode_bus_request(&encode_bus_request("t", "r", &binary)).unwrap();
        assert_eq!(req.payload, binary);
    }

    #[test]
    fn ordinary_payloads_are_not_bus_requests() {
        assert!(decode_bus_request(br#"{"run_id": 42}"#).is_none());
        assert!(decode_bus_request(b"plain text").is_none());
        assert!(decode_bus_request(&[]).is_none());
        // A JSON object that merely has a field of the same name is not an
        // envelope: every envelope field is required and payload_b64 must be
        // valid base64.
        assert!(decode_bus_request(br#"{"reply_to":"t"}"#).is_none());
        assert!(decode_bus_request(
            br#"{"reply_to":"t","request_id":"r","payload_b64":"!!not base64!!"}"#
        )
        .is_none());
    }

    #[test]
    fn request_ids_are_unique() {
        let a = next_request_id();
        let b = next_request_id();
        assert_ne!(a, b);
        assert!(a.starts_with("req-"));
    }
}

// ---------------------------------------------------------------------------
// Plugin-side convenience helpers (`support` feature)
// ---------------------------------------------------------------------------

/// Convenience layer for native Rust plugins: stores the [`HostApi`] pointer
/// received in `plugin_init` and exposes safe, string-based wrappers for every
/// host call, plus a `render_loop` helper for re-rendering a panel when state
/// changes. Purely additive: new functions are appended to the *end* of the
/// C ABI struct, so plugins compiled against an older `plugin_api` keep
/// working unchanged.
pub mod support {
    use super::{HostApi, ProcessMeta, UiEvent, UiNode, next_request_id};
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::sync::atomic::{AtomicPtr, Ordering};
    use std::time::Duration;

    static API: AtomicPtr<HostApi> = AtomicPtr::new(std::ptr::null_mut());

    /// Stores the host API pointer handed to `plugin_init`. Returns false when
    /// the pointer is null (the plugin should return a non-zero error code).
    pub fn init(api: *const HostApi) -> bool {
        if api.is_null() {
            return false;
        }
        API.store(api as *mut HostApi, Ordering::SeqCst);
        true
    }

    /// Runs `f` with the stored host API. `None` before `init` (or after the
    /// host gave a null pointer).
    pub fn with<R>(f: impl FnOnce(&HostApi) -> R) -> Option<R> {
        let ptr = API.load(Ordering::SeqCst);
        if ptr.is_null() {
            return None;
        }
        Some(f(unsafe { &*ptr }))
    }

    fn cstring(s: &str) -> Option<CString> {
        CString::new(s).ok()
    }

    /// Publishes a JSON-serialised payload on `topic`.
    pub fn publish<T: serde::Serialize>(topic: &str, payload: &T) {
        let Ok(bytes) = serde_json::to_vec(payload) else {
            return;
        };
        publish_raw(topic, &bytes);
    }

    /// Publishes raw bytes on `topic`.
    pub fn publish_raw(topic: &str, bytes: &[u8]) {
        let Some(api_topic) = cstring(topic) else { return };
        with(|api| {
            (api.publish)(
                api.host_ctx,
                std::ptr::null(), // the host attributes the message to this plugin
                api_topic.as_ptr(),
                bytes.as_ptr(),
                bytes.len(),
            );
        });
    }

    /// Publishes a plain UTF-8 text payload on `topic`.
    pub fn publish_text(topic: &str, text: &str) {
        publish_raw(topic, text.as_bytes());
    }

    /// Subscribes `callback` to `topic`.
    pub fn subscribe(
        topic: &str,
        callback: extern "C" fn(
            user_data: *mut c_void,
            sender: *const c_char,
            topic: *const c_char,
            payload: *const u8,
            payload_len: usize,
        ),
        user_data: *mut c_void,
    ) {
        let Some(api_topic) = cstring(topic) else { return };
        with(|api| {
            (api.subscribe)(api.host_ctx, api_topic.as_ptr(), callback, user_data);
        });
    }

    /// Renders (or updates) a panel from a [`UiNode`] tree.
    pub fn render(panel_id: &str, title: &str, root: &UiNode) {
        let (Some(id), Some(title), Some(json)) = (
            cstring(panel_id),
            cstring(title),
            cstring(&serde_json::to_string(root).unwrap_or_default()),
        ) else {
            return;
        };
        with(|api| {
            (api.render_panel)(api.host_ctx, id.as_ptr(), title.as_ptr(), json.as_ptr());
        });
    }

    /// Adds an entry to the host's Window menu. With `panel_id` the host
    /// focuses that panel on click AND publishes a click event on
    /// [`MENU_TOPIC`]; without it only the event is published.
    pub fn register_menu(item_id: &str, label: &str, panel_id: Option<&str>) {
        let (Some(id), Some(label)) = (cstring(item_id), cstring(label)) else {
            return;
        };
        let panel = panel_id.and_then(cstring);
        with(|api| {
            let panel_ptr = panel.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
            (api.register_menu_item)(api.host_ctx, id.as_ptr(), label.as_ptr(), panel_ptr);
        });
    }

    /// Opens (or reuses) a WebView2 panel in the host's dock.
    pub fn open_webview(panel_id: &str, title: &str, url_or_html: &str, is_html: bool) {
        let (Some(id), Some(title), Some(content)) = (
            cstring(panel_id),
            cstring(title),
            cstring(url_or_html),
        ) else {
            return;
        };
        with(|api| {
            (api.open_webview_panel)(
                api.host_ctx,
                id.as_ptr(),
                title.as_ptr(),
                content.as_ptr(),
                is_html,
            );
        });
    }

    /// Registers a spawned process in the host's Process Monitor.
    pub fn register_process(pid: u32, name: &str) {
        let Some(name) = cstring(name) else { return };
        with(|api| {
            (api.register_process)(
                api.host_ctx,
                pid,
                name.as_ptr(),
                std::ptr::null(),
            );
        });
    }

    /// Registers a spawned process with optional structured metadata
    /// (`label` / `group`) shown and filterable in the Process Monitor.
    /// Same as [`register_process`] when `metadata` is `None` or empty.
    pub fn register_process_meta(pid: u32, name: &str, metadata: Option<&ProcessMeta>) {
        let Some(name) = cstring(name) else { return };
        let json = metadata.and_then(|m| m.to_json());
        with(|api| {
            let json_c = json.as_ref().and_then(|j| cstring(j));
            let json_ptr = json_c.as_ref().map_or(std::ptr::null(), |j| j.as_ptr());
            (api.register_process_meta)(
                api.host_ctx,
                pid,
                name.as_ptr(),
                std::ptr::null(),
                json_ptr,
            );
        });
    }

    /// Unregisters a process from the host's Process Monitor.
    pub fn unregister_process(pid: u32) {
        with(|api| (api.unregister_process)(api.host_ctx, pid));
    }

    /// Publishes a request on `topic` and asks for the reply on
    /// `reply_topic`. The reply arrives as a normal bus event there — the
    /// caller should `subscribe` to `reply_topic` first. Returns the
    /// correlation id the responder sees in the request envelope, or `None`
    /// when the call was denied (no `bus.publish` capability).
    pub fn bus_request_raw(topic: &str, payload: &[u8], reply_topic: &str) -> Option<String> {
        let request_id = next_request_id();
        let (Some(topic), Some(reply_topic), Some(request_id)) = (
            cstring(topic),
            cstring(reply_topic),
            cstring(&request_id),
        ) else {
            return None;
        };
        let sent = with(|api| -> bool {
            (api.bus_request)(
                api.host_ctx,
                topic.as_ptr(),
                payload.as_ptr(),
                payload.len(),
                reply_topic.as_ptr(),
                request_id.as_ptr(),
            );
            true
        });
        sent.map(|_| request_id.to_string_lossy().into_owned())
    }

    /// Like [`bus_request_raw`], but serialises `payload` to JSON first.
    pub fn bus_request<T: serde::Serialize>(
        topic: &str,
        payload: &T,
        reply_topic: &str,
    ) -> Option<String> {
        let Ok(bytes) = serde_json::to_vec(payload) else {
            return None;
        };
        bus_request_raw(topic, &bytes, reply_topic)
    }

    /// Reads a value from the plugin's own config file
    /// (`plugins/<name>.config.toml`) as raw JSON bytes. `None` when the
    /// capability is denied, the key does not exist, or the host API is not
    /// available. `key` is a dotted TOML path; `""` is the whole document.
    pub fn get_config_raw(key: &str) -> Option<Vec<u8>> {
        let Some(key) = cstring(key) else { return None };
        with(|api| {
            // Phase 1: ask for the required size.
            let needed = (api.get_config)(api.host_ctx, key.as_ptr(), std::ptr::null_mut(), 0);
            if needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed];
            // Phase 2: read into the buffer.
            let written = (api.get_config)(api.host_ctx, key.as_ptr(), buf.as_mut_ptr(), buf.len());
            if written == 0 || written > needed {
                return None;
            }
            buf.truncate(written);
            Some(buf)
        })
        .flatten()
    }

    /// Reads a config value as a [`serde_json::Value`].
    pub fn get_config(key: &str) -> Option<serde_json::Value> {
        let bytes = get_config_raw(key)?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Reads a config value as a string (`""` key is the whole document,
    /// serialised as JSON).
    pub fn get_config_string(key: &str) -> Option<String> {
        let bytes = get_config_raw(key)?;
        String::from_utf8(bytes).ok()
    }

    /// Closes a panel previously opened by this plugin.
    pub fn close_panel(panel_id: &str) {
        let Some(id) = cstring(panel_id) else { return };
        with(|api| (api.close_panel)(api.host_ctx, id.as_ptr()));
    }

    /// Returns true when this plugin holds `capability` (e.g. `"webview"`).
    /// `false` before `init`, when the host gave a null pointer, or when the
    /// host denied the capability.
    pub fn has_capability(capability: &str) -> bool {
        let Some(capability) = cstring(capability) else { return false };
        with(|api| (api.has_capability)(api.host_ctx, capability.as_ptr())).unwrap_or(false)
    }

    /// Decodes a bus payload as a [`UiEvent`] (the payload of
    /// `ui.event.<panel_id>` topics).
    pub fn decode_event(payload: &[u8]) -> Option<UiEvent> {
        serde_json::from_slice(payload).ok()
    }

    /// Re-reads the topic/payload from a bus event callback's raw arguments.
    ///
    /// # Safety
    /// `topic_ptr` must be a valid NUL-terminated UTF-8 string the runner
    /// handed to the callback (it stays valid for the callback's duration).
    pub unsafe fn event_topic(topic_ptr: *const c_char) -> Option<String> {
        if topic_ptr.is_null() {
            return None;
        }
        Some(unsafe { CStr::from_ptr(topic_ptr) }.to_string_lossy().into_owned())
    }

    /// Copies a bus event payload into an owned buffer.
    ///
    /// # Safety
    /// `payload` must point to `len` readable bytes the runner handed to the
    /// callback (they stay valid for the callback's duration).
    pub unsafe fn event_payload(payload: *const u8, len: usize) -> Vec<u8> {
        if payload.is_null() || len == 0 {
            return Vec::new();
        }
        unsafe { std::slice::from_raw_parts(payload, len) }.to_vec()
    }

    /// Calls `tick` every `period` on a background thread until `tick`
    /// returns false. Use it to re-render a panel when its state changed:
    /// the callback checks a dirty flag, renders and returns true.
    pub fn render_loop(period: Duration, mut tick: impl FnMut() -> bool + Send + 'static) {
        std::thread::spawn(move || loop {
            std::thread::sleep(period);
            if !tick() {
                break;
            }
        });
    }
}
