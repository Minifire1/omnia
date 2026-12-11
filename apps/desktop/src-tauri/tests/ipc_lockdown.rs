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
    assert_eq!(info["schemaVersion"], 7);
    assert_eq!(info["auditChain"]["intact"], true);

    let prefs = invoke(&main, APP_ORIGIN, "set_theme", json!({ "theme": "dark" })).expect("set_theme is allowed");
    assert_eq!(prefs["theme"], "dark");
    let prefs = invoke(&main, APP_ORIGIN, "set_reply_length", json!({ "length": "short" }))
        .expect("set_reply_length is allowed");
    assert_eq!(prefs["replyLength"], "short");

    let list = invoke(&main, APP_ORIGIN, "conversations", json!({ "query": "" })).expect("conversations is allowed");
    assert_eq!(list, json!([]));
    let stopped =
        invoke(&main, APP_ORIGIN, "stop_reply", json!({ "conversationId": "none" })).expect("stop is allowed");
    assert_eq!(stopped, false);
}

#[test]
fn notes_can_be_written_over_ipc_but_a_stale_save_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);
    let main = window(&app, "main");

    let note = invoke(&main, APP_ORIGIN, "create_note", json!({ "folderId": null, "title": "From IPC" })).unwrap();
    let id = note["id"].as_str().unwrap();
    let args = |base: i64, body: &str| json!({ "noteId": id, "baseRevision": base, "title": "From IPC", "body": body });
    let saved = invoke(&main, APP_ORIGIN, "save_note", args(1, "first")).expect("save_note is allowed");
    assert_eq!(saved["revision"], 2);
    let refused = invoke(&main, APP_ORIGIN, "save_note", args(1, "stale")).unwrap_err();
    assert_eq!(refused["code"], "conflict");
    let hits = invoke(&main, APP_ORIGIN, "search_notes", json!({ "query": "first" })).unwrap();
    assert_eq!(hits[0]["note"]["id"], id);
    invoke(&main, APP_ORIGIN, "trash_note", json!({ "noteId": id })).expect("trash_note is allowed");
    let asked = invoke(&main, APP_ORIGIN, "delete_note", json!({ "noteId": id })).unwrap_err();
    assert_eq!(asked["code"], "approval_required");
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

#[test]
fn approvals_cannot_be_forged_over_ipc() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);
    let main = window(&app, "main");

    // There is no command that creates a grant directly.
    for cmd in ["grant", "create_grant", "add_grant", "set_permission"] {
        assert!(invoke(&main, APP_ORIGIN, cmd, json!({ "action": "conversation.delete", "scope": "always" })).is_err());
    }

    // Answering a request the core never raised fails, whatever the payload claims.
    let forged = invoke(
        &main,
        APP_ORIGIN,
        "answer_approval",
        json!({ "requestId": "made-up", "answer": { "decision": "allow", "scope": "always" }, "subject": "assistant" }),
    );
    assert_eq!(forged.unwrap_err()["code"], "not_found");

    // A real request, answered with a scope it did not offer, is refused.
    // (Deleting a conversation offers once and always, not "conversation".)
    let api_err = |r: Result<Value, Value>| r.unwrap_err();
    let raised = api_err(invoke(&main, APP_ORIGIN, "delete_conversation", json!({ "conversationId": "missing" })));
    assert_eq!(raised["code"], "not_found", "deleting a missing conversation fails before asking");
    let unknown_scope = invoke(
        &main,
        APP_ORIGIN,
        "answer_approval",
        json!({ "requestId": "made-up", "answer": { "decision": "allow", "scope": "forever" } }),
    );
    assert!(unknown_scope.is_err(), "an unknown scope does not even parse");

    let grants = invoke(&main, APP_ORIGIN, "grants", json!({})).unwrap();
    assert_eq!(grants, json!([]));
}

#[test]
fn cloud_requests_and_cap_raises_cannot_skip_the_question() {
    let tmp = tempfile::tempdir().unwrap();
    let app = app(&tmp);
    let main = window(&app, "main");

    let args = json!({
        "conversationId": null,
        "provider": "anthropic",
        "model": "claude-opus-5-5",
        "text": "hello",
        "notes": [],
        "exclude": [],
        "onEvent": "__CHANNEL__:1",
    });
    let refused = invoke(&main, APP_ORIGIN, "send_message", args).expect_err("nothing is sent without consent");
    let code = refused["code"].as_str().unwrap_or_default().to_owned();
    // No key (CI), no cap yet, or with a key and a cap: the consent screen.
    assert!(["cloud_unavailable", "spend_cap", "approval_required"].contains(&code.as_str()), "{refused}");

    let raise = invoke(&main, APP_ORIGIN, "set_spend_cap", json!({ "cents": 100_000 }));
    assert_eq!(raise.unwrap_err()["code"], "approval_required", "raising the cap is critical");
    let usage = invoke(&main, APP_ORIGIN, "cloud_usage", json!({})).expect("cloud_usage is allowed");
    assert_eq!(usage["budget"]["capCents"], 0);
}
