#![cfg(unix)]

use std::path::Path;
use std::time::Duration;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
#[cfg(target_os = "linux")]
use marcterm_protocol::TabId;
use marcterm_server::{
    api::{ServerState, router},
    auth::{Auth, random_id},
    config::ResumeConfig,
    keys::ApiKeys,
};
#[cfg(target_os = "linux")]
use marcterm_session::{Session, TerminalEvent};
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
        Self::start_configured(data, Some(plugins), ResumeConfig::default()).await
    }

    async fn start_configured(data: &Path, plugins: Option<&Path>, resume: ResumeConfig) -> Self {
        let (_, secret) = ApiKeys::new(data.into()).create(&random_id()).unwrap();
        let state = ServerState::new(Auth::new(data.into()), "plugin-test-server".into())
            .with_shell(Some("/bin/sh".into()))
            .with_resume(resume);
        state
            .initialize_plugins(
                plugins.map(Path::to_path_buf),
                Some("http://127.0.0.1:8787".into()),
            )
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
    for (directory, expected_actions) in [("basic-action", 1)] {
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
        assert_eq!(inventory, json!([{"id": "example", "version": null}]));
        let (status, _) = fixture
            .request("GET", "/api/plugins", "invalid", Value::Null)
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(fixture.state.sessions.lock().await.is_empty());
        fixture.state.shutdown().await;
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn typed_gitui_is_captured_cleared_at_shell_and_restored_after_restart() {
    if Session::resume_user().is_none() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let commands = tempfile::tempdir().unwrap();
    let repository = commands.path().join("repository");
    std::fs::create_dir(&repository).unwrap();
    let executable = commands.path().join("gitui");
    std::fs::copy("/bin/cat", &executable).unwrap();
    let config = format!("[detect.gitui]\nmatch = [{executable:?}]\n");
    let fixture =
        PluginFixture::start_configured(data.path(), None, toml::from_str(&config).unwrap()).await;
    let (status, info) = fixture
        .request(
            "POST",
            "/api/sessions",
            &fixture.token,
            json!({
                "cwd": commands.path(),
            }),
        )
        .await;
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

    let record_path = data
        .path()
        .join("session-workspaces")
        .join(&fixture.workspace_id)
        .join("resume")
        .join(&id);
    let command = format!("{}\n", executable.display());
    assert!(controller.write(b"cd repository\n").unwrap());
    assert!(controller.write(command.as_bytes()).unwrap());
    let saved = read_resume_record(&record_path, |record| record.is_object()).await;
    assert_eq!(saved["cwd"], json!(repository.canonicalize().unwrap()));
    assert!(controller.write(b"\x03").unwrap());
    read_resume_record(&record_path, Value::is_null).await;
    assert!(terminal.is_running());

    assert!(controller.write(command.as_bytes()).unwrap());
    read_resume_record(&record_path, |record| record.is_object()).await;
    fixture.state.shutdown().await;
    drop(controller);
    drop(fixture);

    let recovered =
        PluginFixture::start_configured(data.path(), None, toml::from_str(&config).unwrap()).await;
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

#[cfg(target_os = "linux")]
#[tokio::test]
async fn signed_osc_report_restores_the_trusted_command() {
    if Session::resume_user().is_none() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let config = r#"
[trust.reporter]
command = ["reporter-not-on-path"]
program_path = "/bin/cat"
owner_executable = "/bin/sh"
"#;
    let fixture =
        PluginFixture::start_configured(data.path(), None, toml::from_str(config).unwrap()).await;
    let token_path = data.path().join("token");
    let report_path = data.path().join("report");
    let (status, info) = fixture.request("POST", "/api/sessions", &fixture.token, json!({
        "cwd": data.path(),
        "command": ["/bin/sh", "-c", "/bin/sh -c \"$1\" reporter \"$2\" \"$3\"; wait", "launcher", "umask 077; printf '%s %s' \"$$\" \"$OSC7577_TOKEN\" > \"$1\"; while read input; do cat \"$2\"; printf test-marker; done", token_path, report_path],
    })).await;
    assert_eq!(status, StatusCode::CREATED, "{info}");
    let id = info["id"].as_str().unwrap();
    let terminal = fixture.state.sessions.lock().await[id].clone();
    let controller = terminal.take_control().unwrap();
    let (_, layout) = fixture
        .request("GET", "/api/workspace/layout", &fixture.token, Value::Null)
        .await;
    let (status, body) = fixture.request("PUT", "/api/workspace/layout", &fixture.token, json!({
        "revision": layout["revision"],
        "snapshot": {"projects": [], "loose_tabs": [{
            "id": TabId::new(), "layout": {"Leaf": {"cwd": data.path(), "session_id": id}}, "active_leaf": 0,
        }]},
    })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let identity = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(contents) = tokio::fs::read_to_string(&token_path).await
                && contents
                    .split_once(' ')
                    .is_some_and(|(_, token)| token.len() == 32)
            {
                return contents;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let (pid, token) = identity.split_once(' ').unwrap();
    let pid = pid.parse().unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let command = ["reporter-not-on-path"];
    let record_path = data
        .path()
        .join("session-workspaces")
        .join(&fixture.workspace_id)
        .join("resume")
        .join(id);
    let signed = osc7577::format_report(pid, now, command, None, token).unwrap();
    let forged = osc7577::format_clear(pid, now, "not-the-pane-token").unwrap();
    std::fs::write(
        &report_path,
        format!("{signed}{forged}\x1b]2;other-osc\x07"),
    )
    .unwrap();
    let (_, mut output) = terminal.subscribe(0).unwrap();
    assert!(controller.write(b"report\n").unwrap());
    let displayed = tokio::time::timeout(Duration::from_secs(5), async {
        let mut displayed = Vec::new();
        loop {
            if let TerminalEvent::Output { data, .. } = output.recv().await.unwrap().event() {
                displayed.extend_from_slice(data);
            }
            if displayed
                .windows(b"test-marker".len())
                .any(|window| window == b"test-marker")
            {
                return displayed;
            }
        }
    })
    .await
    .unwrap();
    assert!(!displayed.windows(7).any(|window| window == b"\x1b]7577;"));
    assert!(
        displayed
            .windows(b"\x1b]2;other-osc\x07".len())
            .any(|window| window == b"\x1b]2;other-osc\x07")
    );
    let saved = read_resume_record(&record_path, |record| record.is_object()).await;
    assert_eq!(saved["source"]["Report"]["command"], json!(command));
    let snapshot = terminal.resume_snapshot().unwrap();
    assert_eq!(snapshot.process.pid, pid);
    assert_ne!(terminal.foreground_process().unwrap().unwrap().pid, pid);
    assert_eq!(
        saved["source"]["Report"]["owner_executable"],
        json!(Path::new("/bin/sh").canonicalize().unwrap())
    );

    let rejected =
        osc7577::format_report(pid, now, ["/bin/sh", "-c", "sleep 99"], None, token).unwrap();
    std::fs::write(&report_path, rejected).unwrap();
    assert!(controller.write(b"reject\n").unwrap());
    read_resume_record(&record_path, Value::is_null).await;
    std::fs::write(&report_path, signed).unwrap();
    assert!(controller.write(b"report\n").unwrap());
    read_resume_record(&record_path, |record| record.is_object()).await;
    fixture.state.shutdown().await;
    fixture.state.shutdown().await;
    let shutdown_record: Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    assert_eq!(
        shutdown_record["source"]["Report"]["command"],
        json!(command)
    );
    drop(controller);
    drop(fixture);

    let recovered =
        PluginFixture::start_configured(data.path(), None, toml::from_str(config).unwrap()).await;
    let terminal = recovered
        .state
        .sessions
        .lock()
        .await
        .values()
        .next()
        .unwrap()
        .clone();
    assert_ne!(terminal.id, id);
    let executable = Path::new("/bin/cat").canonicalize().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if terminal
                .resume_snapshot()
                .is_some_and(|snapshot| snapshot.process.executable == executable)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "Trusted command was not relaunched: {:?}",
            terminal.foreground_process()
        )
    });
    assert!(!record_path.exists());
    recovered.state.shutdown().await;
}

#[cfg(target_os = "linux")]
async fn read_resume_record(path: &Path, matches: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(bytes) = tokio::fs::read(path).await
                && let Ok(record) = serde_json::from_slice::<Value>(&bytes)
                && matches(&record)
            {
                return record;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("Native resume did not update its record")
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
    let root = tempfile::tempdir().unwrap();
    PluginFixture::write_plugin(
        root.path(),
        "restore",
        r#"
marcterm.on_message(function(ctx, payload)
    local key = "panels/" .. ctx.panel_key
    if payload.type == "pi.closed" then
        marcterm.storage:delete(key)
        return { saved = false }
    end
    marcterm.storage:set(key, { locator = payload.locator, command = { "pi", "--session", payload.locator } })
    return { saved = true }
end)
"#,
    );
    let fixture = PluginFixture::start(data.path(), root.path()).await;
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
