#![cfg(unix)]

use std::{sync::Arc, time::Duration};

use futures::{SinkExt, StreamExt};
use marcterm_server::{
    api::{ServerState, router},
    auth::{Auth, random_id},
    keys::ApiKeys,
    sessions::Session,
};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct StreamFixture {
    session: Arc<Session>,
    socket: Socket,
    server: tokio::task::JoinHandle<()>,
    directory: tempfile::TempDir,
    key_id: String,
    next_sequence: u64,
}

impl Drop for StreamFixture {
    fn drop(&mut self) {
        self.server.abort();
        let _ = self.session.terminate();
    }
}

impl StreamFixture {
    async fn new() -> Self {
        Self::with_binary(false).await
    }

    async fn with_binary(binary: bool) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let (key, secret) = ApiKeys::new(directory.path().into())
            .create("Stream test")
            .unwrap();
        let auth = Auth::new(directory.path().into());
        let token = auth.login_api_key(&secret).await.unwrap();
        let state = ServerState::new(auth, random_id());
        let workspace = state.create_workspace_session("Stream test").await.unwrap();
        let server_state = state.clone();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = axum_server::from_tcp(listener)
            .unwrap()
            .acceptor(axum_server::accept::NoDelayAcceptor::new());
        let server = tokio::spawn(async move {
            server
                .serve(router(server_state).into_make_service())
                .await
                .unwrap();
        });
        let created: Value = reqwest::Client::new()
            .post(format!("http://{address}/api/sessions"))
            .bearer_auth(&token)
            .header("x-marcterm-session", &workspace.id)
            .json(&json!({"shell": "sh", "cwd": directory.path(), "rows": 24, "columns": 80}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let session = state
            .sessions
            .lock()
            .await
            .get(created["id"].as_str().unwrap())
            .unwrap()
            .clone();
        let mut request = format!("ws://{address}/api/sessions/{}/stream", session.id)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        request
            .headers_mut()
            .insert("x-marcterm-session", workspace.id.parse().unwrap());
        if binary {
            request.headers_mut().insert(
                "sec-websocket-protocol",
                "marcterm.binary.v1".parse().unwrap(),
            );
        }
        let (socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
        assert_eq!(
            response.headers().get("sec-websocket-protocol").is_some(),
            binary
        );
        let mut fixture = Self {
            session,
            socket,
            server,
            directory,
            key_id: key.id,
            next_sequence: 0,
        };
        let mut snapshot_received = false;
        loop {
            let message = fixture.message().await;
            if let Message::Binary(bytes) = &message {
                assert!(binary);
                assert_eq!(bytes[0], 2);
                assert_eq!(u16::from_be_bytes(bytes[9..11].try_into().unwrap()), 24);
                assert_eq!(u16::from_be_bytes(bytes[11..13].try_into().unwrap()), 80);
                assert!(bytes[13..].starts_with(b"\x1bc"));
                snapshot_received = true;
            }
            if let Message::Text(text) = message {
                let event: Value = serde_json::from_str(&text).unwrap();
                if event["type"] == "ready" {
                    fixture.next_sequence = event["next_sequence"].as_u64().unwrap();
                    assert_eq!(event["controlling"], true);
                    break;
                }
            }
        }
        assert_eq!(snapshot_received, binary);
        fixture
            .input("stty -echo\nPS1=''\nprintf 'STREAM_%s\\n' ready\n")
            .await;
        let mut output = Vec::new();
        loop {
            let event = fixture.event().await;
            if event["type"] == "output" {
                output.extend(serde_json::from_value::<Vec<u8>>(event["data"].clone()).unwrap());
                if output
                    .windows(b"STREAM_ready\r\n".len())
                    .any(|window| window == b"STREAM_ready\r\n")
                {
                    break;
                }
            }
        }
        fixture
    }

    async fn input(&mut self, input: &str) {
        self.socket
            .send(Message::Text(
                json!({"type": "input", "data": input.as_bytes()})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
    }

    async fn message(&mut self) -> Message {
        loop {
            let message = tokio::time::timeout(Duration::from_secs(5), self.socket.next())
                .await
                .expect("Stream timed out")
                .expect("Stream ended")
                .unwrap();
            if let Message::Ping(data) = message {
                self.socket.send(Message::Pong(data)).await.unwrap();
            } else {
                return message;
            }
        }
    }

    async fn event(&mut self) -> Value {
        loop {
            let event: Value = match self.message().await {
                Message::Text(text) => serde_json::from_str(&text).unwrap(),
                Message::Binary(bytes) => {
                    assert_eq!(bytes[0], 1);
                    json!({"type": "output", "sequence": u64::from_be_bytes(bytes[1..9].try_into().unwrap()), "data": bytes[9..].to_vec()})
                }
                _ => panic!("Expected a terminal event"),
            };
            if let Some(sequence) = event["sequence"].as_u64() {
                assert_eq!(sequence, self.next_sequence);
                self.next_sequence += 1;
                return event;
            }
        }
    }
}

#[tokio::test]
async fn queued_updates_keep_sequence_order_and_flush_output_before_exit() {
    let mut fixture = StreamFixture::new().await;
    for index in 0..100 {
        fixture.session.resize(25 + index, 80).unwrap();
    }
    fixture
        .input("printf 'STREAM_%s\\n' finished\nexit 7\n")
        .await;
    let mut resized = 0;
    let mut output = Vec::new();
    loop {
        let event = fixture.event().await;
        match event["type"].as_str() {
            Some("resized") => {
                assert_eq!(event["rows"], 25 + resized);
                resized += 1;
            }
            Some("output") => {
                output.extend(serde_json::from_value::<Vec<u8>>(event["data"].clone()).unwrap())
            }
            Some("exit") => {
                assert_eq!(event["code"], 7);
                break;
            }
            other => panic!("Unexpected event {other:?}"),
        }
    }
    assert_eq!(resized, 100);
    assert!(
        output
            .windows(b"STREAM_finished\r\n".len())
            .any(|window| window == b"STREAM_finished\r\n")
    );
}

#[tokio::test]
async fn binary_output_keeps_sequence_order_through_resize_and_exit() {
    let mut fixture = StreamFixture::with_binary(true).await;
    fixture.session.resize(30, 90).unwrap();
    fixture
        .input("printf 'BINARY_%s\\n' finished\nexit 7\n")
        .await;
    let mut resized = false;
    let mut output = Vec::new();
    loop {
        let event = fixture.event().await;
        match event["type"].as_str() {
            Some("resized") => {
                assert_eq!(event["rows"], 30);
                resized = true;
            }
            Some("output") => {
                output.extend(serde_json::from_value::<Vec<u8>>(event["data"].clone()).unwrap())
            }
            Some("exit") => {
                assert_eq!(event["code"], 7);
                break;
            }
            other => panic!("Unexpected event {other:?}"),
        }
    }
    assert!(resized);
    assert!(
        output
            .windows(b"BINARY_finished\r\n".len())
            .any(|window| window == b"BINARY_finished\r\n")
    );
}

#[tokio::test]
async fn sparse_updates_flush_without_waiting_for_a_full_batch() {
    let mut fixture = StreamFixture::new().await;
    fixture.session.resize(30, 90).unwrap();
    let event = fixture.event().await;
    assert_eq!(event["type"], "resized");
    assert_eq!(event["rows"], 30);
    assert_eq!(event["columns"], 90);
}

#[tokio::test]
async fn lagged_streams_close_with_an_explicit_reconnect_reason() {
    let mut fixture = StreamFixture::new().await;
    for index in 0..300 {
        fixture.session.resize(25 + index, 80).unwrap();
    }
    let Message::Close(Some(frame)) = fixture.message().await else {
        panic!("Expected lagged stream to close");
    };
    assert_eq!(u16::from(frame.code), 1013);
    assert_eq!(frame.reason, "Terminal output lagged, reconnect to resume");
}

#[tokio::test]
async fn revoked_credentials_do_not_receive_a_queued_batch() {
    let mut fixture = StreamFixture::new().await;
    ApiKeys::new(fixture.directory.path().into())
        .remove(&fixture.key_id)
        .unwrap();
    for index in 0..100 {
        fixture.session.resize(25 + index, 80).unwrap();
    }
    assert!(matches!(fixture.message().await, Message::Close(_)));
}
