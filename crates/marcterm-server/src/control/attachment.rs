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
            || *attachment.stopped.borrow()
            || attachment.bound.swap(true, Ordering::AcqRel)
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

pub(crate) struct Attachment {
    pub id: String,
    pub session: Arc<Session>,
    pub token: Arc<str>,
    pub ownership: watch::Sender<Option<Arc<ControllerLease>>>,
    pub stopped: watch::Sender<bool>,
    pub ready: watch::Sender<bool>,
    pub commands: async_channel::Sender<TerminalWork>,
    bound: AtomicBool,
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
                stopped: watch::channel(false).0,
                ready: watch::channel(false).0,
                bound: AtomicBool::new(false),
                gate: Mutex::new(()),
                observe: AtomicBool::new(observe),
            }),
            receiver,
        )
    }

    pub fn stop(&self) {
        if let Ok(_guard) = self.gate.lock() {
            self.stopped.send_replace(true);
            if let Some(lease) = self.ownership.send_replace(None) {
                lease.revoke();
            }
            self.commands.close();
        }
    }

    pub fn lease(&self, generation: u64) -> Option<Arc<ControllerLease>> {
        if *self.stopped.borrow() || !*self.ready.borrow() {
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
        if *self.stopped.borrow() {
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
            self.stopped.send_replace(true);
            if let Some(lease) = self.ownership.send_replace(None) {
                lease.revoke();
            }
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
        let mut stopped = self.stopped.subscribe();
        let mut ready = self.ready.subscribe();
        let mut changes = self.session.control_changes();
        async {
            if *stopped.borrow() { return; }
            if !*ready.borrow() {
                tokio::select! {
                    biased;
                    _ = stopped.changed() => return,
                    result = ready.changed() => if result.is_err() { return; },
                }
            }
            loop {
                if *stopped.borrow() || !state.auth.valid(&self.token).await { return; }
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
                    _ = stopped.changed() => return,
                    changed = changes.changed() => if changed.is_err() { return; },
                    command = commands.recv() => {
                        let Ok(command) = command else { return; };
                        if *stopped.borrow() || !state.auth.valid(&self.token).await { return; }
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
