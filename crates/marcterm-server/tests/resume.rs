#![cfg(target_os = "linux")]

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
    config::ResumeConfig,
    keys::ApiKeys,
};
use marcterm_session::{Session, TerminalEvent};
use serde_json::{Value, json};
use tower::ServiceExt;

struct ResumeFixture {
    state: ServerState,
    application: Router,
    token: String,
    workspace_id: String,
}

impl ResumeFixture {
    async fn start(data: &Path, resume: ResumeConfig) -> Self {
        let (_, secret) = ApiKeys::new(data.into()).create(&random_id()).unwrap();
        let state = ServerState::new(Auth::new(data.into()), "resume-test-server".into())
            .with_shell(Some("/bin/sh".into()))
            .with_resume(resume);
        state.restore_workspaces().await.unwrap();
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
                    .create_workspace_session("Resume test")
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
}

impl Drop for ResumeFixture {
    fn drop(&mut self) {
        if let Ok(sessions) = self.state.sessions.try_lock() {
            for session in sessions.values() {
                let _ = session.terminate();
            }
        }
    }
}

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
    let fixture = ResumeFixture::start(data.path(), toml::from_str(&config).unwrap()).await;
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

    let recovered = ResumeFixture::start(data.path(), toml::from_str(&config).unwrap()).await;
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
async fn bot_panel_resumes_after_restart_and_can_still_report_its_checkout() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    if Session::resume_user().is_none() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let executable = data.path().join("bot-program");
    std::fs::copy("/bin/cat", &executable).unwrap();
    let restore = "printf '%s' \"$MARCTERM_CHECKOUT_SOCKET\" > recovered-socket && exec \"$1\"";
    let config = format!(
        "[detect.bot]\nmatch = [{executable:?}]\nrun = [\"/bin/sh\", \"-c\", {restore:?}, \"restore\", {executable:?}]\n"
    );
    let config: ResumeConfig = toml::from_str(&config).unwrap();
    let fixture = ResumeFixture::start(data.path(), config.clone()).await;
    let (status, profile) = fixture
        .request(
            "POST",
            "/api/agent-profiles",
            &fixture.token,
            json!({
                "name": "Reviewer", "icon": "shield", "executable": executable, "args": []
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let panel_id = TabId::new();
    let (status, layout) = fixture
        .request(
            "POST",
            "/api/sessions/agents",
            &fixture.token,
            json!({
                "target": {"type": "standalone"}, "panel_id": panel_id, "profile_id": profile["id"]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let original = &layout["snapshot"]["loose_tabs"][0]["layout"]["Leaf"];
    let record_path = data
        .path()
        .join("session-workspaces")
        .join(&fixture.workspace_id)
        .join("resume")
        .join(panel_id.to_string());
    read_resume_record(&record_path, Value::is_object).await;
    fixture.state.shutdown().await;
    drop(fixture);

    let recovered = ResumeFixture::start(data.path(), config).await;
    let (_, layout) = recovered
        .request(
            "GET",
            "/api/workspace/layout",
            &recovered.token,
            Value::Null,
        )
        .await;
    let current = &layout["snapshot"]["loose_tabs"][0]["layout"]["Leaf"];
    assert_eq!(current["agent"], original["agent"]);
    assert_eq!(current["cwd"], original["cwd"]);
    assert_ne!(current["session_id"], original["session_id"]);
    let sessions = recovered.state.sessions.lock().await;
    assert_eq!(sessions.len(), 1);
    let terminal = sessions
        .get(current["session_id"].as_str().unwrap())
        .unwrap()
        .clone();
    drop(sessions);
    assert!(!terminal.info().unwrap().root_is_shell);

    let recovered_socket = terminal.info().unwrap().cwd.join("recovered-socket");
    let socket = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(path) = tokio::fs::read_to_string(&recovered_socket).await
                && !path.is_empty()
            {
                break path;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut stream = UnixStream::connect(socket).await.unwrap();
    stream
        .write_all(&serde_json::to_vec(&json!({"worktree": data.path()})).unwrap())
        .await
        .unwrap();
    stream.shutdown().await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    assert_eq!(reply, "The reported path is not a Git worktree");
    recovered.state.shutdown().await;
}

#[tokio::test]
async fn signed_osc_report_restores_only_the_trusted_command() {
    if Session::resume_user().is_none() {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let config = r#"
[trust.reporter]
command = ["reporter-not-on-path"]
program_path = "/bin/cat"
owner_executable = "/bin/sh"
discard_reported_suffix = true
"#;
    let fixture = ResumeFixture::start(data.path(), toml::from_str(config).unwrap()).await;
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
    let reported = [command[0], "--append-system-prompt", "Fixture prompt"];
    let signed = osc7577::format_report(pid, now, reported, None, token).unwrap();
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

    let recovered = ResumeFixture::start(data.path(), toml::from_str(config).unwrap()).await;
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
