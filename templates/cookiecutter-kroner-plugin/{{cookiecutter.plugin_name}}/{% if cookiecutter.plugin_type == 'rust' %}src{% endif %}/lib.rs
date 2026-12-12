//! {{cookiecutter.description}}
//!
//! Generálva a Kroner Host cookiecutter sablonból (rust típus).
//! A `support` réteg safe wrappereket ad a C-ABI fölé.

use kroner_plugin_api::{support, ButtonVariant, UiNode, ui_event_topic};

const PANEL_ID: &str = "{{cookiecutter.panel_id}}";

#[no_mangle]
pub unsafe extern "C" fn plugin_init(api: *const kroner_plugin_api::HostApi) -> i32 {
    if !support::init(api) {
        return -1;
    }

    // Feliratkozás a saját panel eseményeire
    let event_topic = ui_event_topic(PANEL_ID);
    support::subscribe(&event_topic, on_event, std::ptr::null_mut());

    render("Elindult");
    0
}

fn render(status: &str) {
    let ui = UiNode::column(vec![
        UiNode::heading("{{cookiecutter.default_panel_title}}"),
        UiNode::muted(status),
        UiNode::button("go_btn", "Mehet", ButtonVariant::Primary),
    ]);
    support::render(PANEL_ID, "{{cookiecutter.default_panel_title}}", &ui);
}

extern "C" fn on_event(
    _user_data: *mut std::ffi::c_void,
    _sender: *const std::ffi::c_char,
    _topic: *const std::ffi::c_char,
    payload: *const u8,
    len: usize,
) {
    let bytes = support::event_payload(payload, len);
    if let Some(ev) = support::decode_event(&bytes) {
        if ev.widget_id == "go_btn" && ev.kind == "click" {
            support::publish("{{cookiecutter.topics_publish}}", &serde_json::json!({ "clicked": true }));
            render("Kattintva");
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn plugin_shutdown() {
    // Alfolyamatok vagy háttérszálak leállítása
}
