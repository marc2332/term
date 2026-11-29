mod connection;
mod events;

use std::sync::Arc;
use std::time::Duration;

use marcterm_protocol::BINARY_PROTOCOL;
use tokio_tungstenite::tungstenite::{
    Error as WebSocketError,
    client::IntoClientRequest,
    error::{ProtocolError, SubProtocolError},
    http::HeaderValue,
};

use crate::transport::connection::{ConnectionAttempt, ConnectionEnd, ReplayCursor};
pub use crate::transport::events::{StreamCommand, StreamEvent, TerminalEvents, TerminalStream};
use crate::{Connection, ConnectionInner};

impl TerminalStream {
    pub(crate) async fn connect(
        connection: Arc<ConnectionInner>,
        session_id: String,
        observe: bool,
    ) -> Result<Self, String> {
        let (commands, receiver) = async_channel::bounded(32);
        let (sender, events) = async_channel::bounded(16);
        let (started, startup) = tokio::sync::oneshot::channel();
        let control = Connection(connection.clone()).control().await;
        tokio::spawn(async move {
            let mut first = Some(started);
            let mut cursor = ReplayCursor::default();
            let mut delay = 1;
            let mut offer_binary = true;
            loop {
                if sender.is_closed() || receiver.is_closed() {
                    break;
                }
                let attachment = match control.attach(session_id.clone(), observe).await {
                    Ok(attachment) => attachment,
                    Err(error) => {
                        if let Some(started) = first.take() {
                            let _ = started.send(Err(error));
                            break;
                        }
                        if sender.send(StreamEvent::Disconnected(error)).await.is_err() {
                            break;
                        }
                        tokio::select! { _ = sender.closed() => break, _ = tokio::time::sleep(Duration::from_secs(1)) => {} }
                        continue;
                    }
                };
                let mut endpoint = connection
                    .endpoint
                    .replacen("https://", "wss://", 1)
                    .replacen("http://", "ws://", 1);
                endpoint.push_str(&format!(
                    "/api/sessions/{session_id}/stream?from={}&attachment_id={}",
                    cursor.next_sequence(),
                    attachment.id
                ));
                let request = endpoint.into_client_request().and_then(|mut request| {
                    if offer_binary {
                        request.headers_mut().insert(
                            "sec-websocket-protocol",
                            HeaderValue::from_static(BINARY_PROTOCOL),
                        );
                    }
                    request.headers_mut().insert(
                        "authorization",
                        format!("Bearer {}", connection.token)
                            .parse()
                            .map_err(|_| {
                                WebSocketError::Io(std::io::Error::other(
                                    "Invalid authentication token",
                                ))
                            })?,
                    );
                    if let Some(id) = &connection.workspace_session {
                        request.headers_mut().insert(
                            "x-marcterm-session",
                            id.parse().map_err(|_| {
                                WebSocketError::Io(std::io::Error::other("Invalid session ID"))
                            })?,
                        );
                    }
                    Ok(request)
                });
                let socket = match request {
                    Ok(request) => tokio::time::timeout(
                        Duration::from_secs(10),
                        tokio_tungstenite::connect_async_with_config(request, None, true),
                    )
                    .await
                    .map_err(|_| {
                        WebSocketError::Io(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "Connection timed out",
                        ))
                    })
                    .and_then(|result| result),
                    Err(error) => Err(error),
                };
                let (socket, response) = match socket {
                    Ok(socket) => socket,
                    Err(WebSocketError::Protocol(ProtocolError::SecWebSocketSubProtocolError(
                        SubProtocolError::NoSubProtocol,
                    ))) if offer_binary => {
                        offer_binary = false;
                        continue;
                    }
                    Err(error) => {
                        let status = match &error {
                            WebSocketError::Http(response) => Some(response.status().as_u16()),
                            _ => None,
                        };
                        let error = error.to_string();
                        if let Some(started) = first.take() {
                            let _ = started.send(Err(error));
                            break;
                        }
                        let fatal = matches!(status, Some(401 | 404 | 409));
                        if sender.send(StreamEvent::Disconnected(error)).await.is_err() || fatal {
                            break;
                        }
                        tokio::select! { _ = sender.closed() => break, _ = tokio::time::sleep(Duration::from_secs(delay)) => {} }
                        delay = (delay * 2).min(10);
                        continue;
                    }
                };
                let binary = response
                    .headers()
                    .get("sec-websocket-protocol")
                    .is_some_and(|protocol| protocol == BINARY_PROTOCOL);
                if first.is_none() {
                    while receiver.try_recv().is_ok() {}
                }
                delay = 1;
                if let Some(started) = first.take() {
                    let _ = started.send(Ok(()));
                }
                let attempt = ConnectionAttempt { socket, binary };
                match attempt
                    .run(&mut cursor, &receiver, &sender, &attachment)
                    .await
                {
                    ConnectionEnd::Stopped | ConnectionEnd::Exited => break,
                    ConnectionEnd::Disconnected(error) => {
                        if sender.send(StreamEvent::Disconnected(error)).await.is_err() {
                            break;
                        }
                    }
                }
                while receiver.try_recv().is_ok() {}
                tokio::select! { _ = sender.closed() => break, _ = tokio::time::sleep(Duration::from_secs(1)) => {} }
            }
        });
        tokio::time::timeout(Duration::from_secs(12), startup)
            .await
            .map_err(|_| "Terminal connection timed out".to_owned())?
            .map_err(|_| "Terminal connection closed during startup".to_owned())??;
        Ok(Self { commands, events })
    }
}
