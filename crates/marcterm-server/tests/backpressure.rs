#![cfg(unix)]

use std::pin::Pin;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::ws::Message;
use futures::{Sink, Stream, task::AtomicWaker};
use marcterm_protocol::ClientCommand;
use marcterm_server::{
    auth::Auth,
    keys::ApiKeys,
    sessions::{CreateSession, Session, TerminalEvent},
    terminal_stream::TerminalConnection,
};
use tokio::sync::{Notify, mpsc};

#[derive(Default)]
struct WriteGate {
    blocked: AtomicBool,
    pending: Notify,
    waker: AtomicWaker,
}

impl WriteGate {
    fn poll(&self, context: &mut Context<'_>) -> Poll<Result<(), ()>> {
        self.waker.register(context.waker());
        if self.blocked.load(Ordering::SeqCst) {
            self.pending.notify_one();
            Poll::Pending
        } else {
            Poll::Ready(Ok(()))
        }
    }

    fn release(&self) {
        self.blocked.store(false, Ordering::SeqCst);
        self.waker.wake();
    }
}

struct Socket {
    incoming: mpsc::Receiver<Result<Message, ()>>,
    outgoing: mpsc::UnboundedSender<Message>,
    gate: Arc<WriteGate>,
}

impl Stream for Socket {
    type Item = Result<Message, ()>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.incoming.poll_recv(context)
    }
}

impl Sink<Message> for Socket {
    type Error = ();

    fn poll_ready(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Result<(), ()>> {
        self.gate.poll(context)
    }

    fn start_send(self: Pin<&mut Self>, message: Message) -> Result<(), ()> {
        self.outgoing.send(message).map_err(|_| ())
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Result<(), ()>> {
        self.gate.poll(context)
    }

    fn poll_close(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Result<(), ()>> {
        self.gate.poll(context)
    }
}

struct Fixture {
    session: Arc<Session>,
    incoming: mpsc::Sender<Result<Message, ()>>,
    outgoing: mpsc::UnboundedReceiver<Message>,
    gate: Arc<WriteGate>,
    task: tokio::task::JoinHandle<()>,
    directory: tempfile::TempDir,
    key_id: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.gate.release();
        self.task.abort();
        let _ = self.session.terminate();
    }
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let (key, secret) = ApiKeys::new(directory.path().into())
            .create("backpressure")
            .unwrap();
        let auth = Arc::new(Auth::new(directory.path().into()));
        let token = auth.login_api_key(&secret).await.unwrap();
        let session = Session::create(CreateSession {
            shell: Some("/bin/sh".into()),
            cwd: Some(directory.path().into()),
            rows: 24,
            columns: 80,
        })
        .unwrap();
        let subscription = session.subscribe(0).unwrap();
        let connection = TerminalConnection::new(session.clone(), auth, token.into(), false, true);
        let gate = Arc::new(WriteGate::default());
        let (incoming, source) = mpsc::channel(8);
        let (sink, outgoing) = mpsc::unbounded_channel();
        let socket = Socket {
            incoming: source,
            outgoing: sink,
            gate: gate.clone(),
        };
        let task = tokio::spawn(connection.run(socket, subscription, 0));
        let mut fixture = Self {
            session,
            incoming,
            outgoing,
            gate,
            task,
            directory,
            key_id: key.id,
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(message) = fixture.outgoing.recv().await {
                if let Message::Text(text) = message {
                    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
                    if value["type"] == "ready" {
                        return;
                    }
                }
            }
            panic!("Connection ended before ready");
        })
        .await
        .unwrap();
        fixture
    }

    async fn block_output(&self) {
        self.gate.blocked.store(true, Ordering::SeqCst);
        self.session.resize(25, 80).unwrap();
        tokio::time::timeout(Duration::from_secs(5), self.gate.pending.notified())
            .await
            .unwrap();
    }

    async fn command(&self, command: ClientCommand) {
        let text = serde_json::to_string(&command).unwrap();
        self.incoming
            .send(Ok(Message::Text(text.into())))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn input_reaches_pty_while_network_output_is_pending() {
    let fixture = Fixture::new().await;
    fixture.block_output().await;
    let next = fixture.session.info().unwrap().next_sequence;
    let (_, mut events) = fixture.session.subscribe(next).unwrap();
    fixture
        .command(ClientCommand::Input {
            data: b"printf 'INPUT_PROGRESS\\n'\n".to_vec(),
        })
        .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut output = Vec::new();
        loop {
            let event = events.recv().await.unwrap();
            if let TerminalEvent::Output { data, .. } = event.event() {
                output.extend_from_slice(data);
                if output
                    .windows(b"INPUT_PROGRESS".len())
                    .any(|bytes| bytes == b"INPUT_PROGRESS")
                {
                    return;
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(fixture.gate.blocked.load(Ordering::SeqCst));
}

#[tokio::test]
async fn demotion_blocks_old_input_while_output_is_pending() {
    let fixture = Fixture::new().await;
    fixture.block_output().await;
    let replacement = fixture.session.take_control().unwrap();
    fixture
        .command(ClientCommand::Resize {
            rows: 90,
            columns: 90,
        })
        .await;
    fixture.command(ClientCommand::TakeControl).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while replacement.is_active() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let info = fixture.session.info().unwrap();
    assert_eq!((info.rows, info.columns), (25, 80));
}

#[tokio::test]
async fn revocation_stops_input_even_with_a_pending_output_write() {
    let mut fixture = Fixture::new().await;
    fixture.block_output().await;
    ApiKeys::new(fixture.directory.path().into())
        .remove(&fixture.key_id)
        .unwrap();
    fixture
        .command(ClientCommand::Resize {
            rows: 90,
            columns: 90,
        })
        .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(lease) = fixture.session.control_if_available().unwrap() {
                drop(lease);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let info = fixture.session.info().unwrap();
    assert_eq!((info.rows, info.columns), (25, 80));
    fixture.gate.release();
    tokio::time::timeout(Duration::from_secs(5), &mut fixture.task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn split_server_writer_flushes_pong_without_terminal_output() {
    let mut fixture = Fixture::new().await;
    fixture
        .incoming
        .send(Ok(Message::Ping(b"heartbeat".as_slice().into())))
        .await
        .unwrap();
    let pong = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Message::Pong(bytes) = fixture.outgoing.recv().await.unwrap() {
                break bytes;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(pong.as_ref(), b"heartbeat");
}

#[tokio::test]
async fn closing_a_reader_cancels_pending_output_and_releases_control() {
    let mut fixture = Fixture::new().await;
    fixture.block_output().await;
    fixture
        .incoming
        .send(Ok(Message::Close(None)))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(lease) = fixture.session.control_if_available().unwrap() {
                drop(lease);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    fixture.gate.release();
    tokio::time::timeout(Duration::from_secs(5), &mut fixture.task)
        .await
        .unwrap()
        .unwrap();
}
