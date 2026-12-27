use std::time::{Duration, Instant};

use marcterm_client::{Connection, StreamCommand, StreamEvent, normalize_endpoint};
use marcterm_protocol::TerminalSize;
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};

#[tokio::test]
async fn control_resends_worktree_interest_after_reconnecting() {
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::extract::ws::{Message, WebSocketUpgrade};
    use marcterm_protocol::CONTROL_PROTOCOL;
    use serde_json::{Value, json};

    let directory = tempfile::tempdir().unwrap();
    let (_, api_key) = marcterm_server::keys::ApiKeys::new(directory.path().to_path_buf())
        .create("Worktree reconnect")
        .unwrap();
    let state = ServerState::new(Auth::new(directory.path().to_path_buf()), random_id());
    let main = directory.path().join("repo");
    let expected = json!({"type": "watch_worktrees", "projects": [main]});
    let event = json!({"type": "worktrees_changed", "projects": [main]});
    let connections = Arc::new(AtomicUsize::new(0));
    let control = move |upgrade: WebSocketUpgrade| {
        let expected = expected.clone();
        let event = event.clone();
        let index = connections.fetch_add(1, Ordering::Relaxed);
        async move {
            upgrade
                .protocols([CONTROL_PROTOCOL])
                .on_upgrade(move |mut socket| async move {
                    let Some(Ok(Message::Text(command))) = socket.recv().await else {
                        panic!("Missing worktree subscription");
                    };
                    assert_eq!(serde_json::from_str::<Value>(&command).unwrap(), expected);
                    if index == 0 {
                        socket.send(Message::Close(None)).await.unwrap();
                    } else {
                        socket
                            .send(Message::Text(event.to_string().into()))
                            .await
                            .unwrap();
                        while socket.recv().await.is_some() {}
                    }
                })
        }
    };
    let application = axum::Router::new()
        .route("/api/control", axum::routing::get(control))
        .fallback_service(router(state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, application).await.unwrap() });
    let connection = Connection::connect(&endpoint, &api_key, None)
        .await
        .unwrap();
    let control = connection.control().await;
    let mut changes = control.subscribe();
    control.watch_worktrees(HashSet::from([main.clone()]));
    tokio::time::timeout(
        Duration::from_secs(10),
        changes.wait_for(|state| {
            state.connected && state.epoch == 2 && state.worktree_revisions.contains_key(&main)
        }),
    )
    .await
    .expect("client did not resubscribe on reconnect")
    .unwrap();
    control.close();
    server.abort();
}

#[test]
fn http_and_https_endpoints_are_allowed_without_embedded_credentials() {
    assert_eq!(
        normalize_endpoint("localhost:8787").unwrap(),
        "http://localhost:8787"
    );
    assert_eq!(
        normalize_endpoint("http://127.0.0.1:8787/").unwrap(),
        "http://127.0.0.1:8787"
    );
    assert_eq!(
        normalize_endpoint("http://192.168.1.2:8787").unwrap(),
        "http://192.168.1.2:8787"
    );
    assert_eq!(
        normalize_endpoint("http://terminal.example:8787/").unwrap(),
        "http://terminal.example:8787"
    );
    assert_eq!(
        normalize_endpoint("http://[2001:db8::1]:8787/").unwrap(),
        "http://[2001:db8::1]:8787"
    );
    assert!(normalize_endpoint("ftp://terminal.example").is_err());
    assert!(normalize_endpoint("https://owner:password@example.com").is_err());
    assert!(normalize_endpoint("https://example.com/?token=secret").is_err());
}

#[tokio::test]
async fn oversized_chunked_http_responses_are_rejected() {
    let application = axum::Router::new().route(
        "/api/identity",
        axum::routing::get(|| async {
            let chunks = futures::stream::iter(
                (0..513).map(|_| Ok::<_, std::io::Error>(vec![b' '; 16 * 1024])),
            );
            axum::body::Body::from_stream(chunks)
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, application).await.unwrap();
    });
    let error = Connection::connect(&endpoint, &"a".repeat(16), None)
        .await
        .err()
        .unwrap();
    task.abort();
    assert_eq!(error, "Server response exceeds 8 MiB");
}

struct Server {
    runtime: tokio::runtime::Runtime,
    state: ServerState,
    task: tokio::task::JoinHandle<()>,
    _directory: tempfile::TempDir,
    endpoint: String,
    api_key: String,
}

impl Server {
    fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let (_, api_key) = marcterm_server::keys::ApiKeys::new(directory.path().to_path_buf())
            .create("Client test")
            .unwrap();
        let state = ServerState::new(Auth::new(directory.path().to_path_buf()), random_id());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (endpoint, task) = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let application = router(state.clone());
            let task = tokio::spawn(async move {
                axum::serve(listener, application).await.unwrap();
            });
            (endpoint, task)
        });
        Self {
            runtime,
            state,
            task,
            _directory: directory,
            endpoint,
            api_key,
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.runtime.block_on(self.state.shutdown());
        self.task.abort();
    }
}

fn next_event(stream: &marcterm_client::TerminalStream) -> StreamEvent {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(event) = stream.events.try_recv() {
            return event;
        }
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for terminal data"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn concurrent_terminal_attachments_observe_only_while_another_client_controls() {
    let server = Server::start();
    server.runtime.block_on(async {
        let keys = marcterm_server::keys::ApiKeys::new(server._directory.path().to_path_buf());
        let (_, secret) = keys.create("Control test").unwrap();
        let connection = Connection::connect(&server.endpoint, &secret, None)
            .await
            .unwrap();
        let session = connection.create_session(None).await.unwrap();
        let barrier = std::sync::Barrier::new(2);
        let attach = || {
            barrier.wait();
            let stream = server
                .runtime
                .block_on(connection.terminal(session.id.clone(), false))
                .unwrap();
            let mut controlling = None;
            loop {
                match next_event(&stream) {
                    StreamEvent::ControlChanged(value) => controlling = Some(value),
                    StreamEvent::Ready => break,
                    _ => {}
                }
            }
            (stream, controlling.unwrap())
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(&attach);
            let second = scope.spawn(&attach);
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(first.1, second.1);
        let (controller, observer) = if first.1 {
            (first.0, second.0)
        } else {
            (second.0, first.0)
        };
        drop(controller);
        while !matches!(next_event(&observer), StreamEvent::ControlChanged(true)) {}
        assert!(
            connection
                .session(&session.id)
                .await
                .unwrap()
                .controller_attached
        );
        assert_eq!(connection.sessions().await.unwrap().len(), 1);
    });
}

#[cfg(unix)]
#[test]
fn new_terminal_clients_receive_a_screen_snapshot_before_live_output() {
    let server = Server::start();
    server.runtime.block_on(async {
        let connection = Connection::connect(&server.endpoint, &server.api_key, None)
            .await
            .unwrap();
        let session = connection.create_session(None).await.unwrap();
        let controller = connection
            .terminal(session.id.clone(), false)
            .await
            .unwrap();
        while !matches!(next_event(&controller), StreamEvent::Ready) {}
        controller
            .commands
            .send_blocking(StreamCommand::Input {
                data: b"printf '\\033[2J\\033[Hsnapshot-%s\\033[3;7H' ready\n".to_vec(),
            })
            .unwrap();
        let mut output = Vec::new();
        loop {
            if let StreamEvent::Output(data) = next_event(&controller) {
                output.extend(data);
                if String::from_utf8_lossy(&output).contains("snapshot-ready") {
                    break;
                }
            }
        }
        let observer = connection.terminal(session.id.clone(), true).await.unwrap();
        assert!(matches!(next_event(&observer), StreamEvent::Resized { .. }));
        let StreamEvent::Output(snapshot) = next_event(&observer) else {
            panic!("Expected snapshot bytes");
        };
        assert!(snapshot.starts_with(b"\x1bc"));
        assert!(String::from_utf8_lossy(&snapshot).contains("snapshot-ready"));
        while !matches!(next_event(&observer), StreamEvent::Ready) {}
    });
}

#[test]
fn explicit_observers_leave_idle_terminals_uncontrolled() {
    let server = Server::start();
    server.runtime.block_on(async {
        let connection = Connection::connect(&server.endpoint, &server.api_key, None)
            .await
            .unwrap();
        let session = connection.create_session(None).await.unwrap();
        let observer = connection.terminal(session.id.clone(), true).await.unwrap();
        let mut controlling = None;
        loop {
            match next_event(&observer) {
                StreamEvent::ControlChanged(value) => controlling = Some(value),
                StreamEvent::Ready => break,
                _ => {}
            }
        }
        assert_eq!(controlling, Some(false));
        assert!(
            !connection
                .session(&session.id)
                .await
                .unwrap()
                .controller_attached
        );
    });
}

#[test]
fn api_keys_connect_and_revocation_invalidates_active_clients() {
    let server = Server::start();
    server.runtime.block_on(async {
        let keys = marcterm_server::keys::ApiKeys::new(server._directory.path().to_path_buf());
        let (info, secret) = keys.create("Phone").unwrap();
        assert!(
            Connection::connect(&server.endpoint, "short", None)
                .await
                .is_err()
        );
        assert!(
            Connection::connect(&server.endpoint, "BadApiKey1234567", None)
                .await
                .is_err()
        );
        let connection = Connection::connect(&server.endpoint, &secret, None)
            .await
            .unwrap();
        assert!(connection.sessions().await.is_ok());
        let reconnected =
            Connection::connect(&server.endpoint, &secret, Some(connection.server_id()))
                .await
                .unwrap();
        connection.logout().await.unwrap();
        assert!(reconnected.sessions().await.is_ok());
        keys.remove(&info.id).unwrap();
        assert!(reconnected.sessions().await.is_err());
        assert!(
            Connection::connect(&server.endpoint, &secret, None)
                .await
                .is_err()
        );
    });
}

#[cfg(target_os = "linux")]
#[test]
fn zoom_updates_pty_pixels_even_when_the_grid_is_unchanged() {
    use marcterm_protocol::TerminalEvent;
    use rustix::termios::tcgetwinsize;
    use std::fs::File;

    let server = Server::start();
    server.runtime.block_on(async {
        let connection = Connection::connect(&server.endpoint, &server.api_key, None)
            .await
            .unwrap();
        let info = connection
            .create_session_with_size(None, 26, 98)
            .await
            .unwrap();
        let stream = connection.terminal(info.id.clone(), false).await.unwrap();
        while !matches!(next_event(&stream), StreamEvent::Ready) {}
        let session = server.state.sessions.lock().await[&info.id].clone();
        let process = session.foreground_process().unwrap().unwrap();
        let tty = File::open(format!("/proc/{}/fd/0", process.pid)).unwrap();
        let sequence = session.info().unwrap().next_sequence;

        for (pixel_width, pixel_height) in [(784, 442), (1078, 624)] {
            let size = TerminalSize {
                rows: 26,
                columns: 98,
                pixel_width,
                pixel_height,
            };
            stream
                .commands
                .send_blocking(StreamCommand::Resize(size))
                .unwrap();
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let actual = tcgetwinsize(&tty).unwrap();
                    if (actual.ws_xpixel, actual.ws_ypixel) == (pixel_width, pixel_height) {
                        assert_eq!((actual.ws_row, actual.ws_col), (26, 98));
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        }
        let (replay, _) = session.subscribe(sequence).unwrap();
        assert!(
            !replay
                .iter()
                .any(|event| matches!(event, TerminalEvent::Resized { .. }))
        );
    });
}

#[test]
fn real_client_logs_in_streams_and_reconnects_to_a_real_server() {
    let server = Server::start();
    server.runtime.block_on(async {
        assert!(
            Connection::connect(&server.endpoint, "invalid", None)
                .await
                .is_err()
        );
        let connection = Connection::connect(&server.endpoint, &server.api_key, None)
            .await
            .unwrap();
        assert!(connection.sessions().await.unwrap().is_empty());
        assert!(
            Connection::connect(&server.endpoint, &server.api_key, Some(&random_id()))
                .await
                .is_err()
        );
        let session = connection.create_session(None).await.unwrap();
        let stream = connection
            .terminal(session.id.clone(), false)
            .await
            .unwrap();
        while !matches!(next_event(&stream), StreamEvent::Ready) {}
        stream
            .commands
            .send_blocking(StreamCommand::Resize(TerminalSize {
                rows: 29,
                columns: 91,
                pixel_width: 819,
                pixel_height: 522,
            }))
            .unwrap();
        let command = if std::env::consts::OS == "windows" {
            "echo client-ready\r\n"
        } else {
            "printf 'client-%s\\n' ready\n"
        };
        stream
            .commands
            .send_blocking(StreamCommand::Input {
                data: command.as_bytes().to_vec(),
            })
            .unwrap();
        let mut output = Vec::new();
        loop {
            match next_event(&stream) {
                StreamEvent::Output(bytes) => {
                    output.extend(bytes);
                    if String::from_utf8_lossy(&output).contains("client-ready") {
                        break;
                    }
                }
                StreamEvent::Disconnected(error) => panic!("{error}"),
                _ => {}
            }
        }
        drop(stream);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let sessions = connection.sessions().await.unwrap();
            let info = sessions.iter().find(|info| info.id == session.id).unwrap();
            assert!(!info.exited);
            if !info.controller_attached {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        let stream = connection
            .terminal(session.id.clone(), false)
            .await
            .unwrap();
        while !matches!(next_event(&stream), StreamEvent::Ready) {}
        drop(stream);
        connection.terminate(&session.id).await.unwrap();
        assert!(connection.sessions().await.unwrap().is_empty());
        connection.logout().await.unwrap();
        assert!(connection.sessions().await.is_err());
    });
}

#[test]
fn taking_control_transfers_input_and_sizing_without_recreating_the_session() {
    let server = Server::start();
    server.runtime.block_on(async {
        let connection = Connection::connect(&server.endpoint, &server.api_key, None)
            .await
            .unwrap();
        let session = connection.create_session(None).await.unwrap();
        let original = connection
            .terminal(session.id.clone(), false)
            .await
            .unwrap();
        while !matches!(next_event(&original), StreamEvent::Ready) {}
        let observer = connection
            .terminal(session.id.clone(), false)
            .await
            .unwrap();
        let mut observed = false;
        loop {
            match next_event(&observer) {
                StreamEvent::ControlChanged(false) => observed = true,
                StreamEvent::Ready => break,
                StreamEvent::Disconnected(error) => panic!("{error}"),
                _ => {}
            }
        }
        assert!(observed);
        observer
            .commands
            .send_blocking(StreamCommand::TakeControl)
            .unwrap();
        while !matches!(next_event(&observer), StreamEvent::ControlChanged(true)) {}
        while !matches!(next_event(&original), StreamEvent::ControlChanged(false)) {}
        observer
            .commands
            .send_blocking(StreamCommand::Resize(TerminalSize::new(33, 93)))
            .unwrap();
        while !matches!(
            next_event(&observer),
            StreamEvent::Resized {
                rows: 33,
                columns: 93
            }
        ) {}
        original
            .commands
            .send_blocking(StreamCommand::Resize(TerminalSize::new(61, 141)))
            .unwrap();
        drop(original);
        observer
            .commands
            .send_blocking(StreamCommand::Input {
                data: b"printf 'take-%s\\n' control\r".to_vec(),
            })
            .unwrap();
        let mut output = Vec::new();
        loop {
            match next_event(&observer) {
                StreamEvent::Output(bytes) => {
                    output.extend(bytes);
                    if String::from_utf8_lossy(&output).contains("take-control") {
                        break;
                    }
                }
                StreamEvent::Disconnected(error) => panic!("{error}"),
                _ => {}
            }
        }
        let info = connection.session(&session.id).await.unwrap();
        assert_eq!((info.rows, info.columns), (33, 93));
        assert!(info.controller_attached);
        assert_eq!(connection.sessions().await.unwrap().len(), 1);
    });
}

#[test]
fn shared_layout_revisions_reject_stale_client_writes() {
    let server = Server::start();
    server.runtime.block_on(async {
    let first = Connection::connect(&server.endpoint, &server.api_key, None).await.unwrap();
    let second = Connection::connect(&server.endpoint, &server.api_key, None).await.unwrap();
    let initial = first.workspace_layout().await.unwrap();
    assert_eq!(initial.revision, 0);
    assert!(initial.snapshot.is_none());
    let snapshot = serde_json::json!({"started_at":0,"saved_at":0,"projects":[],"loose_tabs":[],"active_tab":0});
    let saved = first
        .save_workspace_layout(0, snapshot.clone())
        .await.unwrap()
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert!(
        second
            .save_workspace_layout(
                0,
                serde_json::json!({"projects":[],"loose_tabs":[],"active_tab":3})
            )
            .await.unwrap()
            .is_none()
    );
    let current = second.workspace_layout().await.unwrap();
    assert_eq!(current.revision, 1);
    assert_eq!(current.snapshot, Some(snapshot.clone()));
    assert_eq!(
        second
            .save_workspace_layout(current.revision, snapshot)
            .await.unwrap()
            .unwrap()
            .revision,
        2
    );
    assert_eq!(first.workspace_layout().await.unwrap().revision, 2);
    assert_eq!(
        reqwest::get(format!("{}/api/workspace/layout", server.endpoint))
            .await.unwrap()
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    });
}
