//! Proves the webview's reach is limited to the OMNIA command API.
//!
//! These tests build the app with its real configuration and capability
//! files on Tauri's mock runtime and send raw IPC requests, the way a
//! compromised page would. The end-to-end suite repeats the key checks in
//! the real WebView2 window on Windows.

use omnia_app::{Core, with_commands};
use omnia_kernel::DataDir;
use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;
use tauri::{App, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

fn app(tmp: &tempfile::TempDir) -> App<MockRuntime> {
    with_commands(mock_builder())
        .manage(Core::open(DataDir::at(tmp.path())))
        .build(tauri::generate_context!())
        .expect("app builds with the real config")
}

fn window(app: &App<MockRuntime>, label: &str) -> WebviewWindow<MockRuntime> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::default()).build().unwrap()
}

fn invoke(window: &WebviewWindow<MockRuntime>, origin: &str, cmd: &str, args: Value) -> Result<Value, Value> {
    get_ipc_response(
        window,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: origin.parse().unwrap(),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().unwrap())
}

/// The origin Tauri serves the bundled UI from, which counts as "local".
#[cfg(windows)]
const APP_ORIGIN: &str = "http://tauri.localhost";
#[cfg(not(windows))]
const APP_ORIGIN: &str = "tauri://localhost";

#[test]
fn the_main_window_can_use_the_command_api() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);
    let main = window(&app, "main");

    let info = invoke(&main, APP_ORIGIN, "app_info", json!({})).expect("app_info is allowed");
    assert_eq!(info["schemaVersion"], 2);

    let prefs = invoke(&main, APP_ORIGIN, "set_theme", json!({ "theme": "dark" })).expect("set_theme is allowed");
    assert_eq!(prefs["theme"], "dark");

    let list = invoke(&main, APP_ORIGIN, "conversations", json!({ "query": "" })).expect("conversations is allowed");
    assert_eq!(list, json!([]));
    let stopped =
        invoke(&main, APP_ORIGIN, "stop_reply", json!({ "conversationId": "none" })).expect("stop is allowed");
    assert_eq!(stopped, false);
}

#[test]
fn the_ollama_address_cannot_be_pointed_off_this_pc() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);
    let main = window(&app, "main");
    let refused = invoke(&main, APP_ORIGIN, "set_ollama_url", json!({ "url": "http://203.0.113.9:11434" }));
    assert_eq!(refused.unwrap_err()["code"], "not_local");
}

#[test]
fn filesystem_http_shell_and_other_plugins_are_unreachable() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);
    let main = window(&app, "main");

    let attempts = [
        ("plugin:fs|read_text_file", json!({ "path": "C:\\Windows\\win.ini" })),
        ("plugin:fs|write_text_file", json!({ "path": "C:\\temp\\x.txt", "data": "x" })),
        ("plugin:http|fetch", json!({ "clientConfig": { "url": "https://example.com", "method": "GET" } })),
        ("plugin:shell|execute", json!({ "program": "cmd", "args": ["/c", "echo"] })),
        ("plugin:shell|open", json!({ "path": "https://example.com" })),
        ("plugin:opener|open_url", json!({ "url": "https://example.com" })),
        ("plugin:process|exit", json!({ "code": 0 })),
        ("plugin:window|close", json!({ "label": "main" })),
        ("plugin:webview|create_webview_window", json!({ "options": { "label": "x", "url": "https://example.com" } })),
        ("plugin:path|resolve_directory", json!({ "directory": 18 })),
        ("plugin:app|version", json!({})),
    ];
    for (cmd, args) in attempts {
        let result = invoke(&main, APP_ORIGIN, cmd, args);
        assert!(result.is_err(), "{cmd} must be denied, got {result:?}");
    }
}

#[test]
fn unknown_commands_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);
    let main = window(&app, "main");
    assert!(invoke(&main, APP_ORIGIN, "read_any_file", json!({ "path": "/etc/passwd" })).is_err());
}

#[test]
fn other_windows_and_remote_origins_get_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);

    let other = window(&app, "popup");
    assert!(invoke(&other, APP_ORIGIN, "app_info", json!({})).is_err(), "only the main window is granted");

    let main = window(&app, "main");
    let remote = invoke(&main, "https://attacker.example", "app_info", json!({}));
    assert!(remote.is_err(), "remote pages must not reach the API, got {remote:?}");
}
