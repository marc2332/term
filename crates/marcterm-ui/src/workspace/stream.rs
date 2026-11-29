use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::prelude::*;
use freya::terminal::*;
use marcterm_client::{StreamCommand, StreamEvent, TerminalEvents};

use crate::workspace::{RemotePhase, WorkspaceBackend};

#[derive(Clone, Copy, PartialEq)]
enum ReplayPhase {
    Replaying,
    Live,
}

#[derive(Clone, Copy, PartialEq)]
enum PanelRole {
    Controller,
    Observer,
}

struct PanelAccess {
    replay: Cell<ReplayPhase>,
    role: Cell<PanelRole>,
}

impl PanelAccess {
    fn new() -> Self {
        Self {
            replay: Cell::new(ReplayPhase::Replaying),
            role: Cell::new(PanelRole::Controller),
        }
    }

    fn accepts_input(&self) -> bool {
        self.replay.get() == ReplayPhase::Live && self.role.get() == PanelRole::Controller
    }

    fn live_phase(&self) -> Option<RemotePhase> {
        (self.replay.get() == ReplayPhase::Live).then(|| match self.role.get() {
            PanelRole::Controller => RemotePhase::Ready,
            PanelRole::Observer => RemotePhase::Observing,
        })
    }

    fn control_changed(&self, controlling: bool) -> PanelRole {
        self.role.replace(if controlling {
            PanelRole::Controller
        } else {
            PanelRole::Observer
        })
    }
}

struct ServerPtyBackend {
    commands: Rc<RefCell<Option<async_channel::Sender<StreamCommand>>>>,
    output: Rc<RefCell<Option<TerminalOutput>>>,
    access: Rc<PanelAccess>,
    applying_size: Rc<Cell<bool>>,
    viewport: Rc<Cell<(u16, u16)>>,
    measured: Option<async_channel::Sender<()>>,
    sent_size: Rc<Cell<Option<(u16, u16)>>>,
    preserved: State<HashSet<TerminalId>>,
    id: TerminalId,
}

impl TerminalBackend for ServerPtyBackend {
    /// Connects incoming server output to the terminal parser.
    fn start(&mut self, output: TerminalOutput) -> Result<(), TerminalError> {
        *self.output.borrow_mut() = Some(output);
        Ok(())
    }

    /// Queues bounded input chunks when the terminal is live and locally controlled.
    fn write(&mut self, data: &[u8]) -> Result<(), TerminalError> {
        if !self.access.accepts_input() {
            return Ok(());
        }
        let commands = self.commands.borrow();
        let sender = commands.as_ref().ok_or(TerminalError::Closed)?;
        for bytes in data.chunks(4096) {
            sender
                .try_send(StreamCommand::Input {
                    data: bytes.to_vec(),
                })
                .map_err(|_| TerminalError::WriteError("Remote input queue is busy".into()))?;
        }
        Ok(())
    }

    /// Records measured size and sends changed dimensions when ownership and sizing policy allow it.
    fn resize(&mut self, rows: u16, columns: u16) {
        if self.applying_size.get() {
            return;
        }

        let size = (rows.clamp(1, 1000), columns.clamp(1, 1000));
        self.viewport.set(size);
        if let Some(measured) = self.measured.take() {
            let _ = measured.try_send(());
        }

        if !self.access.accepts_input() || self.preserved.peek().contains(&self.id) {
            return;
        }
        if self.sent_size.get() == Some(size) {
            return;
        }
        if let Some(sender) = self.commands.borrow().as_ref()
            && sender
                .try_send(StreamCommand::Resize {
                    rows: size.0,
                    columns: size.1,
                })
                .is_ok()
        {
            self.sent_size.set(Some(size));
        }
    }
}

/// Creates or reconnects a terminal, recreating missing or exited server sessions.
pub fn terminal(
    backend: Rc<WorkspaceBackend>,
    cwd: Option<PathBuf>,
    existing: Option<String>,
) -> Result<TerminalHandle, TerminalError> {
    connect_terminal(backend, cwd, existing, true)
}

/// Attaches to an existing server session without recreating missing or exited PTYs.
pub(crate) fn attach_terminal(
    backend: Rc<WorkspaceBackend>,
    cwd: Option<PathBuf>,
    session_id: String,
) -> Result<TerminalHandle, TerminalError> {
    connect_terminal(backend, cwd, Some(session_id), false)
}

/// Creates a terminal handle and manages its server session, output, and connection status.
fn connect_terminal(
    workspace_backend: Rc<WorkspaceBackend>,
    cwd: Option<PathBuf>,
    existing: Option<String>,
    recreate: bool,
) -> Result<TerminalHandle, TerminalError> {
    let id = TerminalId::new();
    if !recreate && let Some(session_id) = &existing {
        workspace_backend
            .metadata
            .borrow_mut()
            .insert(id, (session_id.clone(), cwd.clone().unwrap_or_default()));
    }
    let active: HashSet<_> = workspace_backend.pumps.borrow().keys().copied().collect();
    {
        let mut phases = workspace_backend.phases;
        phases.write().retain(|id, _| active.contains(id));
    }
    {
        let mut grids = workspace_backend.grids;
        grids.write().retain(|id, _| active.contains(id));
    }
    {
        let mut preserved = workspace_backend.preserved;
        preserved.write().retain(|id| active.contains(id));
    }
    let output = Rc::new(RefCell::new(None));
    let commands = Rc::new(RefCell::new(None));
    let access = Rc::new(PanelAccess::new());
    let applying_size = Rc::new(Cell::new(false));
    let viewport = Rc::new(Cell::new((24, 80)));
    let sent_size = Rc::new(Cell::new(None));
    let (measured_sender, measured_receiver) = async_channel::bounded(1);
    let handle = TerminalHandle::new(
        id,
        ServerPtyBackend {
            commands: commands.clone(),
            output: output.clone(),
            access: access.clone(),
            applying_size: applying_size.clone(),
            viewport: viewport.clone(),
            measured: Some(measured_sender),
            sent_size: sent_size.clone(),
            preserved: workspace_backend.preserved,
            id,
        },
        Some(10000),
    )?;
    let mut phases = workspace_backend.phases;
    phases.write().insert(id, RemotePhase::Connecting);
    let backend = workspace_backend.clone();
    let worker_handle = handle.clone();
    let task = spawn_in_window(async move {
        let result = {
            let connection = backend.connection.clone();
            async {
                let create_connection = connection.clone();
                let create_viewport = viewport.clone();
                let create = |previous_session_id| async move {
                    measured_receiver
                        .recv()
                        .await
                        .map_err(|_| "Terminal closed before layout".to_owned())?;

                    let (rows, columns) = create_viewport.get();
                    create_connection
                        .create_or_restore_session(
                            cwd.map(|path| path.to_string_lossy().into_owned()),
                            rows,
                            columns,
                            previous_session_id,
                        )
                        .await
                };

                let info = if let Some(existing) = existing {
                    match connection.session(&existing).await {
                        Ok(info) if !recreate || !info.exited => info,
                        Ok(_) => create(Some(existing)).await?,
                        Err(error) if recreate && error.is_not_found() => {
                            create(Some(existing)).await?
                        }
                        Err(error) => return Err(String::from(error)),
                    }
                } else {
                    create(None).await?
                };
                let stream = connection.terminal(info.id.clone(), false).await?;
                Ok((info, stream))
            }
            .await
        };
        match result {
            Ok((info, stream)) => {
                let mut grids = backend.grids;
                grids.write().insert(id, (info.rows, info.columns));
                backend
                    .metadata
                    .borrow_mut()
                    .insert(id, (info.id, PathBuf::from(info.cwd)));
                backend.register_terminal(id);
                backend
                    .commands
                    .borrow_mut()
                    .insert(id, stream.commands.clone());
                *commands.borrow_mut() = Some(stream.commands);
                let mut events = TerminalEvents::new(stream.events);
                let mut parsing_time = Duration::ZERO;

                while let Ok(event) = events.recv().await {
                    match event {
                        StreamEvent::Output(data) => {
                            let started = Instant::now();
                            backend.activity.borrow_mut().insert(id, started);
                            let received = worker_handle.output_received();
                            futures::pin_mut!(received);
                            let _ = futures::poll!(received.as_mut());
                            let sender = output.borrow().clone();
                            if sender.is_none_or(|sender| sender.write(data).is_err()) {
                                break;
                            }
                            received.await;
                            parsing_time += started.elapsed();

                            // Let the window event loop render during sustained output.
                            if parsing_time >= Duration::from_millis(4) {
                                async_io::Timer::after(Duration::from_millis(1)).await;
                                parsing_time = Duration::ZERO;
                            }
                        }
                        StreamEvent::Resized { rows, columns } => {
                            let mut grids = backend.grids;
                            grids.write().insert(id, (rows, columns));
                            applying_size.set(true);
                            worker_handle.resize(rows, columns);
                            applying_size.set(false);
                        }
                        StreamEvent::Ready => {
                            access.replay.set(ReplayPhase::Live);
                            if let Some(phase) = access.live_phase() {
                                phases.write().insert(id, phase);
                            }
                            if access.accepts_input() {
                                sent_size.set(None);
                                let size = viewport.get();
                                worker_handle.resize(size.0, size.1);
                            }
                        }
                        StreamEvent::ControlChanged(controlling) => {
                            let previous = access.control_changed(controlling);
                            let mut preserved = backend.preserved;
                            if controlling && previous == PanelRole::Observer {
                                preserved.write().remove(&id);
                            } else if !controlling {
                                preserved.write().insert(id);
                            }
                            if let Some(phase) = access.live_phase() {
                                phases.write().insert(id, phase);
                                if controlling {
                                    sent_size.set(None);
                                    let size = viewport.get();
                                    worker_handle.resize(size.0, size.1);
                                }
                            }
                        }
                        StreamEvent::Disconnected(error) => {
                            access.replay.set(ReplayPhase::Replaying);
                            phases.write().insert(id, RemotePhase::Failed(error));
                        }
                        StreamEvent::Exit(_) => {
                            phases.write().insert(id, RemotePhase::Exited);
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                phases.write().insert(id, RemotePhase::Failed(error));
            }
        }
        backend.commands.borrow_mut().remove(&id);
        *output.borrow_mut() = None;
        *commands.borrow_mut() = None;
    });
    workspace_backend.pumps.borrow_mut().insert(id, task);
    Ok(handle)
}
