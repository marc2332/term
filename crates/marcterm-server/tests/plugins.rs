#![cfg(unix)]

use std::path::Path;
use std::time::Duration;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use marcterm_protocol::TabId;
use marcterm_server::{
    api::{ServerState, router},
    auth::{Auth, random_id},
    keys::ApiKeys,
};
use serde_json::{Value, json};
use tower::ServiceExt;

struct PluginFixture {
    state: ServerState,
    application: Router,
    token: String,
    workspace_id: String,
}

impl PluginFixture {
    async fn start(data: &Path, plugins: &Path) -> Self {
        let (_, secret) = ApiKeys::new(data.into()).create(&random_id()).unwrap();
        let state = ServerState::new(Auth::new(data.into()), "plugin-test-server".into())
            .with_shell(Some("/bin/sh".into()));
        state
            .initialize_plugins(Some(plugins.into()), Some("http://127.0.0.1:8787".into()))
            .await
            .unwrap();
        let token = state.auth.login_api_key(&secret).await.unwrap();
        let mut fixture = Self {
            application: router(state.clone()),
            state,
            token,
            workspace_id: String::new(),
        };
        let (_, sessions) = fixture
            .request("GET", "/api/workspaces", &fixture.token, Value::Null)
            .await;
        fixture.workspace_id = match sessions[0]["id"].as_str() {
            Some(id) => id.to_owned(),
            None => {
                fixture
                    .state
                    .create_workspace_session("Plugin test")
                    .await
                    .unwrap()
                    .id
            }
        };
        fixture
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let response = self
            .application
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .header("x-marcterm-session", &self.workspace_id)
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            },
        )
    }

    async fn action(&self, plugin: &str, name: &str, args: Value) -> Value {
        let (status, result) = self
            .request(
                "POST",
                &format!("/api/plugins/{plugin}/actions/{name}"),
                &self.token,
                json!({"args": args}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        result
    }

    async fn wait_for_record(
        &self,
        key: &str,
        matches: impl Fn(Option<&Value>) -> bool,
    ) -> Option<Value> {
        let path = self
            .state
            .auth
            .data_directory()
            .join("plugins/restore/storage.json");
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(bytes) = tokio::fs::read(&path).await
                    && let Ok(document) = serde_json::from_slice::<Value>(&bytes)
                    && matches(document["values"].get(key))
                {
                    return document["values"].get(key).cloned();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("Restore plugin did not update its record")
    }

    fn write_plugin(directory: &Path, id: &str, source: &str) {
        std::fs::create_dir_all(directory).unwrap();
        std::fs::write(
            directory.join("init.lua"),
            format!("return {{ plugins = {{ {{ id = '{id}', entry = 'main.lua' }} }} }}"),
        )
        .unwrap();
        std::fs::write(directory.join("main.lua"), source).unwrap();
    }
}

impl Drop for PluginFixture {
    fn drop(&mut self) {
        if let Ok(sessions) = self.state.sessions.try_lock() {
            for session in sessions.values() {
                let _ = session.terminate();
            }
        }
    }
}

const STORAGE_PLUGIN: &str = r#"
marcterm.action { name = "set", title = "Set", run = function(_, args)
    marcterm.storage:set(args.key, args.value)
end }
marcterm.action { name = "get", title = "Get", run = function(_, args)
    return marcterm.storage:get(args.key)
end }
marcterm.action { name = "delete", title = "Delete", run = function(_, args)
    marcterm.storage:delete(args.key)
end }
"#;

#[tokio::test]
async fn plugin_inventory_reports_declared_version_without_actions() {
    let data = tempfile::tempdir().unwrap();
    let plugins = tempfile::tempdir().unwrap();
    PluginFixture::write_plugin(plugins.path(), "versioned", "return { version = '1.2.3' }");
    let fixture = PluginFixture::start(data.path(), plugins.path()).await;
    let (status, inventory) = fixture
        .request("GET", "/api/plugins", &fixture.token, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(inventory, json!([{"id": "versioned", "version": "1.2.3"}]));
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn shipped_examples_load_without_implicitly_launching_programs() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins");
    for (directory, expected_actions) in [("basic-action", 1), ("restore", 0)] {
        let data = tempfile::tempdir().unwrap();
        let fixture = PluginFixture::start(data.path(), &examples.join(directory)).await;
        let (status, actions) = fixture
            .request("GET", "/api/plugins/actions", &fixture.token, Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(actions.as_array().unwrap().len(), expected_actions);
        let (status, inventory) = fixture
            .request("GET", "/api/plugins", &fixture.token, Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            inventory,
            json!([{"id": if directory == "basic-action" { "example" } else { "restore" }, "version": null}])
        );
        let (status, _) = fixture
            .request("GET", "/api/plugins", "invalid", Value::Null)
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(fixture.state.sessions.lock().await.is_empty());
        fixture.state.shutdown().await;
    }
}

#[tokio::test]
async fn typed_gitui_is_captured_cleared_at_shell_and_restored_after_restart() {
    let data = tempfile::tempdir().unwrap();
    let commands = tempfile::tempdir().unwrap();
    let repository = commands.path().join("repository");
    std::fs::create_dir(&repository).unwrap();
    let executable = commands.path().join("gitui");
    std::fs::copy("/bin/cat", &executable).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins/restore");
    let fixture = PluginFixture::start(data.path(), &root).await;
    let (status, info) = fixture.request("POST", "/api/sessions", &fixture.token, json!({
        "cwd": commands.path(),
        "command": ["/bin/sh", "-c", "PATH=\"$1:$PATH\"; export PATH; exec /bin/sh", "shell", commands.path()],
    })).await;
    assert_eq!(status, StatusCode::CREATED, "{info}");
    let id = info["id"].as_str().unwrap().to_owned();
    let terminal = fixture
        .state
        .sessions
        .lock()
        .await
        .get(&id)
        .unwrap()
        .clone();
    let controller = terminal.take_control().unwrap();
    let (_, layout) = fixture
        .request("GET", "/api/workspace/layout", &fixture.token, Value::Null)
        .await;
    let snapshot = json!({ "projects": [], "loose_tabs": [{
        "id": TabId::new(), "worktree": null, "custom_title": null, "group": null,
        "layout": {"Leaf": {"cwd": commands.path(), "session_id": id}}, "active_leaf": 0,
    }] });
    let (status, _) = fixture
        .request(
            "PUT",
            "/api/workspace/layout",
            &fixture.token,
            json!({
                "revision": layout["revision"], "snapshot": snapshot,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    assert!(controller.write(b"cd repository\ngitui\n").unwrap());
    let key = format!("panels/{id}");
    let saved = fixture
        .wait_for_record(&key, |record| record.is_some())
        .await
        .unwrap();
    assert_eq!(saved["kind"], "gitui");
    assert_eq!(
        saved["command"],
        json!([executable.canonicalize().unwrap()])
    );
    assert_eq!(saved["cwd"], json!(repository.canonicalize().unwrap()));
    assert!(controller.write(b"\x03").unwrap());
    fixture
        .wait_for_record(&key, |record| record.is_none())
        .await;
    assert!(terminal.is_running());

    assert!(controller.write(b"gitui\n").unwrap());
    fixture
        .wait_for_record(&key, |record| record.is_some())
        .await;
    fixture.state.shutdown().await;
    drop(controller);
    drop(fixture);

    let recovered = PluginFixture::start(data.path(), &root).await;
    let (_, layout) = recovered
        .request(
            "GET",
            "/api/workspace/layout",
            &recovered.token,
            Value::Null,
        )
        .await;
    let current = layout["snapshot"]["loose_tabs"][0]["layout"]["Leaf"]["session_id"]
        .as_str()
        .unwrap();
    assert_ne!(current, id);
    let terminal = recovered
        .state
        .sessions
        .lock()
        .await
        .get(current)
        .unwrap()
        .clone();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let inspected = terminal.clone();
            if tokio::task::spawn_blocking(move || inspected.foreground_process())
                .await
                .unwrap()
                .unwrap()
                .is_some_and(|process| {
                    process.executable == Some(executable.canonicalize().unwrap())
                })
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        terminal.info().unwrap().cwd,
        repository.canonicalize().unwrap()
    );
    assert_eq!(recovered.state.sessions.lock().await.len(), 1);
    recovered.state.shutdown().await;
}

#[tokio::test]
async fn storage_survives_restart_is_private_and_reports_write_failure() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    PluginFixture::write_plugin(root.path(), "first", STORAGE_PLUGIN);
    let first = PluginFixture::start(data.path(), root.path()).await;
    first
        .action(
            "first",
            "set",
            json!({"key": "session", "value": "conversation-123"}),
        )
        .await;
    first.state.shutdown().await;
    drop(first);

    let second = PluginFixture::start(data.path(), root.path()).await;
    assert_eq!(
        second
            .action("first", "get", json!({"key": "session"}))
            .await,
        "conversation-123"
    );
    second.state.shutdown().await;
    drop(second);

    PluginFixture::write_plugin(root.path(), "other", STORAGE_PLUGIN);
    let other = PluginFixture::start(data.path(), root.path()).await;
    assert!(
        other
            .action("other", "get", json!({"key": "session"}))
            .await
            .is_null()
    );
    other
        .action("other", "set", json!({"key": "session", "value": "kept"}))
        .await;
    let path = data.path().join("plugins/other/storage.json");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let (status, _) = other
        .request(
            "POST",
            "/api/plugins/other/actions/set",
            &other.token,
            json!({"args":{"key":"session","value":"not-saved"}}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    other.state.shutdown().await;
}

#[tokio::test]
async fn restore_hook_recovers_server_layout_and_duplicate_requests_reattach() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    PluginFixture::write_plugin(
        root.path(),
        "restore",
        r#"
marcterm.action { name = "open", title = "Open", run = function(ctx)
    local panel = marcterm.open_panel { workspace_session_id = ctx.workspace_session_id, command = { "/bin/sh" } }
    marcterm.storage:set("panels/" .. panel.panel_key, { command = { "/bin/sh" } })
    return panel
end }
marcterm.hook("terminal.creating", function(ctx)
    if not ctx.panel_key then return end
    local saved = marcterm.storage:get("panels/" .. ctx.panel_key)
    if saved then
        ctx.command = saved.command
        marcterm.storage:set("last_restore", ctx.panel_key)
    end
end)
marcterm.action { name = "last", title = "Last", run = function()
    return marcterm.storage:get("last_restore")
end }
"#,
    );
    let first = PluginFixture::start(data.path(), root.path()).await;
    let opened = tokio::time::timeout(
        Duration::from_secs(10),
        first.action("restore", "open", json!({})),
    )
    .await
    .unwrap();
    let old = opened["session_id"].as_str().unwrap().to_owned();
    first.state.shutdown().await;
    drop(first);

    let recovered = PluginFixture::start(data.path(), root.path()).await;
    assert_eq!(
        recovered.action("restore", "last", json!({})).await,
        opened["panel_key"]
    );
    let (status, layout) = recovered
        .request(
            "GET",
            "/api/workspace/layout",
            &recovered.token,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let current = layout["snapshot"]["loose_tabs"][0]["layout"]["Leaf"]["session_id"]
        .as_str()
        .unwrap();
    assert_ne!(current, old);
    let request = json!({"restore_session_id": old});
    let (first, second) = tokio::join!(
        recovered.request("POST", "/api/sessions", &recovered.token, request.clone()),
        recovered.request("POST", "/api/sessions", &recovered.token, request),
    );
    assert_eq!(first.0, StatusCode::CREATED);
    assert_eq!(second.0, StatusCode::CREATED);
    assert_eq!(first.1["id"], current);
    assert_eq!(second.1["id"], current);
    assert_eq!(recovered.state.sessions.lock().await.len(), 1);
    let (status, closed) = recovered
        .request(
            "PUT",
            "/api/workspace/layout",
            &recovered.token,
            json!({"revision": layout["revision"], "snapshot": {"projects": [], "loose_tabs": []}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    assert!(closed.get("panel_keys").is_none());
    assert!(closed.get("replacements").is_none());
    assert!(recovered.state.sessions.lock().await.is_empty());
    recovered.state.shutdown().await;
}

#[tokio::test]
async fn reports_use_terminal_scoped_credentials_and_acknowledge_storage() {
    let data = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins/restore");
    let fixture = PluginFixture::start(data.path(), &root).await;
    let token_file = data.path().join("report-token.json");
    let (status, session) = fixture.request("POST", "/api/sessions", &fixture.token, json!({
        "command": ["/bin/sh", "-c", "printf '%s' \"$MARCTERM_PLUGIN_TOKENS\" > \"$1\"; exec /bin/sh", "capture", token_file],
    })).await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    let tokens: Value = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(bytes) = tokio::fs::read(&token_file).await
                && let Ok(tokens) = serde_json::from_slice(&bytes)
            {
                break tokens;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let reporting_token = tokens["restore"].as_str().unwrap();
    let locator = data.path().join("conversation.jsonl");
    let body = json!({"payload":{
        "type":"pi.session", "locator":locator, "locator_format":"file", "cwd":data.path(),
    }});
    assert_eq!(
        fixture
            .request("POST", "/api/plugins/report", &fixture.token, body.clone())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, acknowledged) = fixture
        .request("POST", "/api/plugins/report", reporting_token, body.clone())
        .await;
    assert_eq!(status, StatusCode::OK, "{acknowledged}");
    assert_eq!(acknowledged["saved"], true);
    let storage_path = data.path().join("plugins/restore/storage.json");
    let stored: Value = serde_json::from_slice(&std::fs::read(&storage_path).unwrap()).unwrap();
    let key = format!("panels/{}", session["id"].as_str().unwrap());
    assert_eq!(stored["values"][&key]["locator"], json!(locator));
    assert_eq!(
        stored["values"][&key]["command"],
        json!(["pi", "--session", locator])
    );
    let (status, cleared) = fixture
        .request(
            "POST",
            "/api/plugins/report",
            reporting_token,
            json!({"payload":{"type":"pi.closed"}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cleared["saved"], false);
    let stored: Value = serde_json::from_slice(&std::fs::read(&storage_path).unwrap()).unwrap();
    assert!(stored["values"].get(&key).is_none());
    fixture
        .request(
            "DELETE",
            &format!("/api/sessions/{}", session["id"].as_str().unwrap()),
            &fixture.token,
            Value::Null,
        )
        .await;
    assert_eq!(
        fixture
            .request("POST", "/api/plugins/report", reporting_token, body)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn terminal_start_capture_precedes_exit_cleanup_for_short_lived_commands() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    PluginFixture::write_plugin(
        root.path(),
        "restore",
        &format!(
            r#"
{STORAGE_PLUGIN}
marcterm.on("terminal.started", function(ctx)
    assert(ctx.command[1] == "/bin/true")
    marcterm.storage:set("running/" .. ctx.panel_key, ctx.command)
end)
marcterm.on("terminal.exited", function(ctx)
    marcterm.storage:delete("running/" .. ctx.panel_key)
    marcterm.storage:set("exited", true)
end)
"#
        ),
    );
    let fixture = PluginFixture::start(data.path(), root.path()).await;
    let (status, session) = fixture
        .request(
            "POST",
            "/api/sessions",
            &fixture.token,
            json!({"command":["/bin/true"]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if fixture
                .action("restore", "get", json!({"key":"exited"}))
                .await
                == true
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let key = format!("running/{}", session["id"].as_str().unwrap());
    assert!(
        fixture
            .action("restore", "get", json!({"key":key}))
            .await
            .is_null()
    );
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn failed_workspace_commit_cleans_up_the_uncommitted_terminal() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    PluginFixture::write_plugin(
        root.path(),
        "open",
        r#"
marcterm.action { name = "shell", title = "Shell", run = function(ctx)
    return marcterm.open_panel { workspace_session_id = ctx.workspace_session_id, command = { "/bin/sh" } }
end }
"#,
    );
    let fixture = PluginFixture::start(data.path(), root.path()).await;
    std::fs::create_dir_all(
        data.path()
            .join("session-workspaces")
            .join(&fixture.workspace_id)
            .join("layout.json"),
    )
    .unwrap();
    let (status, _) = fixture
        .request(
            "POST",
            "/api/plugins/open/actions/shell",
            &fixture.token,
            json!({"args":{}}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(fixture.state.sessions.lock().await.is_empty());
    fixture.state.shutdown().await;
}

#[tokio::test]
async fn explicit_invalid_plugin_directory_and_corrupt_workspace_fail_startup() {
    let data = tempfile::tempdir().unwrap();
    let state = ServerState::new(Auth::new(data.path().into()), random_id());
    assert!(
        state
            .initialize_plugins(Some(data.path().join("missing")), None)
            .await
            .is_err()
    );
    let session = state
        .create_workspace_session("Corrupt test")
        .await
        .unwrap();
    let workspace = data.path().join("session-workspaces").join(session.id);
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(workspace.join("layout.json"), "broken").unwrap();
    assert!(state.initialize_plugins(None, None).await.is_err());
    assert_eq!(
        std::fs::read_to_string(workspace.join("layout.json")).unwrap(),
        "broken"
    );
}
