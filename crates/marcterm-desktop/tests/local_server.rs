#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use marcterm_client::{Connection, StreamEvent, TerminalStream};
use marcterm_server::local::LocalServer;
use rio_vt::{
    ansi::CursorShape,
    crosswords::{Crosswords, CrosswordsSize, formatter::FormatOptions},
    event::{VoidListener, WindowId},
    performer::handler::Processor,
};

struct BackgroundServer(Child);

impl BackgroundServer {
    fn start(state_directory: &Path) -> Self {
        Self(
            Command::new(env!("CARGO_BIN_EXE_marcterm"))
                .arg("--run-local-server")
                .env("XDG_STATE_HOME", state_directory)
                .env("XDG_CONFIG_HOME", state_directory.join("config"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    fn descriptor(&mut self, directory: &Path) -> LocalServer {
        let path = directory.join("marcterm/local-server/connection.json");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(contents) = std::fs::read(&path) {
                return serde_json::from_slice(&contents).unwrap();
            }
            assert!(
                self.0.try_wait().unwrap().is_none(),
                "Local server exited before publishing its connection"
            );
            assert!(
                Instant::now() < deadline,
                "Local server did not become ready"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    async fn restore(stream: &TerminalStream) -> Crosswords<VoidListener> {
        let mut terminal = Crosswords::new(
            CrosswordsSize::new(80, 24),
            CursorShape::Block,
            VoidListener,
            WindowId::from(0),
            0,
            1000,
        );
        let mut processor = Processor::default();
        let mut ready = false;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match stream.events.recv().await.unwrap() {
                    StreamEvent::Resized { rows, columns } => terminal
                        .resize(CrosswordsSize::new(usize::from(columns), usize::from(rows))),
                    StreamEvent::Output(data) => processor.advance(&mut terminal, &data),
                    StreamEvent::Ready => ready = true,
                    StreamEvent::ControlChanged(_) => {}
                    other => panic!("Unexpected startup event: {other:?}"),
                }
                if ready && terminal.format(FormatOptions::plain()).contains("ready>") {
                    break;
                }
            }
        })
        .await
        .unwrap();
        terminal
    }
}

impl Drop for BackgroundServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn managed_local_server_is_private_unique_and_keeps_sessions_after_logout() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let mut server = BackgroundServer::start(directory.path());
    let descriptor = directory
        .path()
        .join("marcterm/local-server/connection.json");
    let local = server.descriptor(directory.path());
    assert!(local.endpoint.starts_with("http://127.0.0.1:"));
    assert_eq!(
        std::fs::metadata(&descriptor).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let connection = runtime
        .block_on(Connection::connect(
            &local.endpoint,
            &local.api_key,
            Some(&local.id),
        ))
        .unwrap();
    let workspace = runtime
        .block_on(connection.create_workspace_session("Local test"))
        .unwrap();
    let connection = connection.for_workspace_session(&workspace.id).unwrap();
    let session = runtime.block_on(connection.create_session(None)).unwrap();
    runtime.block_on(connection.logout()).unwrap();
    let connection = runtime
        .block_on(Connection::connect(
            &local.endpoint,
            &local.api_key,
            Some(&local.id),
        ))
        .unwrap()
        .for_workspace_session(&workspace.id)
        .unwrap();
    let sessions = runtime.block_on(connection.sessions()).unwrap();
    assert!(sessions.iter().any(|existing| existing.id == session.id));

    let mut duplicate = BackgroundServer::start(directory.path());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = duplicate.0.try_wait().unwrap() {
            assert!(!status.success());
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Duplicate local server did not exit"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        runtime
            .block_on(connection.sessions())
            .unwrap()
            .iter()
            .any(|existing| existing.id == session.id)
    );
    runtime.block_on(connection.terminate(&session.id)).unwrap();
    runtime.block_on(connection.logout()).unwrap();
}

#[test]
fn fresh_local_server_panels_start_at_the_requested_size_without_blank_history() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let shell = directory.path().join("shell");
    std::fs::write(
        &shell,
        "#!/bin/sh\nstty size > \"$0.size\"\nprintf 'ready> '\nread command\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).unwrap();
    let config = directory.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("marcterm-server.toml"),
        format!("shell = {:?}\n", shell.to_str().unwrap()),
    )
    .unwrap();
    let mut server = BackgroundServer::start(directory.path());
    let local = server.descriptor(directory.path());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let connection = Connection::connect(&local.endpoint, &local.api_key, Some(&local.id))
            .await
            .unwrap();
        let workspace = connection
            .create_workspace_session("Viewport test")
            .await
            .unwrap();
        let connection = connection.for_workspace_session(&workspace.id).unwrap();
        for (rows, columns) in [(48, 95), (24, 47)] {
            let session = connection
                .create_session_with_size(None, rows, columns)
                .await
                .unwrap();
            let controller = connection
                .terminal(session.id.clone(), false)
                .await
                .unwrap();
            let terminal = BackgroundServer::restore(&controller).await;
            assert_eq!(
                (terminal.screen_lines(), terminal.columns()),
                (usize::from(rows), usize::from(columns))
            );
            assert_eq!(terminal.history_size(), 0);
            assert_eq!(
                std::fs::read_to_string(shell.with_extension("size"))
                    .unwrap()
                    .trim(),
                format!("{rows} {columns}")
            );

            let observer = connection.terminal(session.id.clone(), true).await.unwrap();
            let restored = BackgroundServer::restore(&observer).await;
            assert_eq!(restored.history_size(), 0);
            assert_eq!(
                (restored.screen_lines(), restored.columns()),
                (usize::from(rows), usize::from(columns))
            );
            connection.terminate(&session.id).await.unwrap();
        }
    });
}
