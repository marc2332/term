use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use marcterm_protocol::{ControlError, ControlEvent};
use tokio::sync::watch;

use crate::api::ServerState;
use crate::sessions::{ControllerLease, Session};

#[derive(Default)]
pub(crate) struct AttachmentRegistry(Mutex<HashMap<String, Weak<Attachment>>>);

impl AttachmentRegistry {
    pub fn insert(&self, attachment: &Arc<Attachment>) -> Result<(), String> {
        let mut entries = self
            .0
            .lock()
            .map_err(|_| "Attachment registry unavailable")?;
        entries.retain(|_, entry| entry.strong_count() > 0);
        if entries.len() >= 4096 {
            return Err("Attachment limit reached".into());
        }
        entries.insert(attachment.id.clone(), Arc::downgrade(attachment));
        Ok(())
    }

    pub fn bind(&self, id: &str, session_id: &str, token: &str) -> Option<Arc<Attachment>> {
        let attachment = self.0.lock().ok()?.get(id)?.upgrade()?;
        if attachment.session.id != session_id
            || attachment.token.as_ref() != token
            || !attachment.bind()
        {
            return None;
        }
        Some(attachment)
    }
}

pub(crate) enum TerminalWork {
    Input(Arc<ControllerLease>, Vec<u8>),
    Resize(Arc<ControllerLease>, u16, u16),
    TakeControl(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AttachmentPhase {
    Registered,
    Bound,
    Ready,
    Stopped,
}

pub(crate) struct Attachment {
    pub id: String,
    pub session: Arc<Session>,
    pub token: Arc<str>,
    pub ownership: watch::Sender<Option<Arc<ControllerLease>>>,
    phase: watch::Sender<AttachmentPhase>,
    pub commands: async_channel::Sender<TerminalWork>,
    gate: Mutex<()>,
    observe: AtomicBool,
}

impl Attachment {
    pub fn new(
        session: Arc<Session>,
        token: Arc<str>,
        observe: bool,
    ) -> (Arc<Self>, async_channel::Receiver<TerminalWork>) {
        let (commands, receiver) = async_channel::bounded(32);
        (
            Arc::new(Self {
                id: format!("{:032x}", rand::random::<u128>()),
                session,
                token,
                commands,
                ownership: watch::channel(None).0,
                phase: watch::channel(AttachmentPhase::Registered).0,
                gate: Mutex::new(()),
                observe: AtomicBool::new(observe),
            }),
            receiver,
        )
    }

    fn advance(&self, from: AttachmentPhase, to: AttachmentPhase) -> bool {
        self.phase.send_if_modified(|phase| {
            if *phase != from {
                return false;
            }
            *phase = to;
            true
        })
    }

    fn bind(&self) -> bool {
        self.advance(AttachmentPhase::Registered, AttachmentPhase::Bound)
    }

    pub fn finish_replay(&self) -> bool {
        self.advance(AttachmentPhase::Bound, AttachmentPhase::Ready)
    }

    pub fn is_stopped(&self) -> bool {
        *self.phase.borrow() == AttachmentPhase::Stopped
    }

    pub async fn wait_stopped(&self) {
        let mut phase = self.phase.subscribe();
        let _ = phase
            .wait_for(|phase| *phase == AttachmentPhase::Stopped)
            .await;
    }

    pub fn stop(&self) {
        if let Ok(_guard) = self.gate.lock() {
            self.stop_locked();
        }
    }

    fn stop_locked(&self) {
        self.phase.send_replace(AttachmentPhase::Stopped);
        if let Some(lease) = self.ownership.send_replace(None) {
            lease.revoke();
        }
        self.commands.close();
    }

    pub fn lease(&self, generation: u64) -> Option<Arc<ControllerLease>> {
        if *self.phase.borrow() != AttachmentPhase::Ready {
            return None;
        }
        self.ownership
            .borrow()
            .as_ref()
            .filter(|lease| lease.generation() == generation)
            .cloned()
    }

    fn publish(
        &self,
        lease: Option<Arc<ControllerLease>>,
        request_id: Option<u64>,
        events: &async_channel::Sender<ControlEvent>,
    ) -> bool {
        let Ok(_guard) = self.gate.lock() else {
            return false;
        };
        if self.is_stopped() {
            return false;
        }
        let generation = lease.as_ref().map(|lease| lease.generation());
        self.ownership.send_replace(lease);
        if events
            .try_send(ControlEvent::TerminalControl {
                request_id,
                session_id: self.session.id.clone(),
                attachment_id: self.id.clone(),
                generation,
            })
            .is_err()
        {
            self.stop_locked();
            return false;
        }
        true
    }

    pub async fn run(
        self: Arc<Self>,
        state: ServerState,
        commands: async_channel::Receiver<TerminalWork>,
        events: async_channel::Sender<ControlEvent>,
    ) {
        let mut phase = self.phase.subscribe();
        let mut changes = self.session.control_changes();
        async {
            if phase.wait_for(|phase| matches!(phase, AttachmentPhase::Ready | AttachmentPhase::Stopped)).await.is_err() {
                return;
            }
            loop {
                if self.is_stopped() || !state.auth.valid(&self.token).await { return; }
                let current = self.ownership.borrow().clone();
                if !current.as_ref().is_some_and(|lease| lease.is_active()) {
                    let session = self.session.clone();
                    let lease = if self.observe.load(Ordering::Acquire) { None } else {
                        match tokio::task::spawn_blocking(move || session.control_if_available()).await {
                            Ok(Ok(lease)) => lease.map(Arc::new),
                            _ => return,
                        }
                    };
                    if !self.publish(lease, None, &events) { return; }
                }
                tokio::select! {
                    biased;
                    _ = phase.changed() => return,
                    changed = changes.changed() => if changed.is_err() { return; },
                    command = commands.recv() => {
                        let Ok(command) = command else { return; };
                        if self.is_stopped() || !state.auth.valid(&self.token).await { return; }
                        let applied = match command {
                            TerminalWork::Input(lease, data) => tokio::task::spawn_blocking(move || lease.write(&data)).await,
                            TerminalWork::Resize(lease, rows, columns) => tokio::task::spawn_blocking(move || lease.resize(rows, columns)).await,
                            TerminalWork::TakeControl(request_id) => {
                                let session = self.session.clone();
                                let lease = match tokio::task::spawn_blocking(move || session.take_control()).await {
                                    Ok(Ok(lease)) => Arc::new(lease),
                                    _ => return,
                                };
                                if !state.auth.valid(&self.token).await { return; }
                                self.observe.store(false, Ordering::Release);
                                if !self.publish(Some(lease), Some(request_id), &events) { return; }
                                continue;
                            }
                        };
                        if !matches!(applied, Ok(Ok(true))) {
                            let _ = events.try_send(ControlEvent::Error {
                                request_id: None, attachment_id: Some(self.id.clone()),
                                code: ControlError::StaleControl,
                                message: "Terminal input was rejected or delivery is uncertain. It will not be retried".into(),
                            });
                            return;
                        }
                    }
                }
            }
        }.await;
        self.stop();
        let _ = events.try_send(ControlEvent::TerminalDetached {
            request_id: 0,
            attachment_id: self.id.clone(),
        });
    }
}

pub(crate) struct OutputBinding(pub Arc<Attachment>);

impl Drop for OutputBinding {
    fn drop(&mut self) {
        self.0.stop();
    }
}
