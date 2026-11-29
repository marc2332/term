use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::prelude::*;
use freya::terminal::*;
use marcterm_client::{Connection, StreamCommand, StreamEvent, TerminalEvents};
use serde_json::{Map, Value};

use crate::config::Config;
use crate::state::{AppAction, AppChannel, AppState, AppStation, PendingSplit, WorkspaceClient};
use freya::radio::RadioAsyncReducer;

#[derive(Clone, PartialEq)]
pub enum RemotePhase {
    Connecting,
    TakingControl,
    Ready,
    Observing,
    Failed(String),
    Exited,
}

impl RemotePhase {
    /// Returns the connection or ownership message shown over the terminal.
    pub fn notice(&self) -> Option<&str> {
        match self {
            Self::Connecting => Some("Connecting to server…"),
            Self::TakingControl => Some("Taking control…"),
            Self::Observing => Some("Read-only terminal"),
            Self::Failed(error) => Some(error),
            Self::Ready | Self::Exited => None,
        }
    }
}

pub struct WorkspaceBackend {
    /// Authenticated server connection shared by workspace requests and terminal streams.
    pub connection: Connection,
    /// Cached server workspace documents indexed by filename.
    files: RefCell<Map<String, Value>>,
    /// Bounded queue of workspace document writes for the background persistence worker.
    writes: async_channel::Sender<(String, Value)>,
    /// Latest workspace or terminal error, consumed when the UI checks for failures.
    errors: State<Option<String>>,
    /// Reactive connection and ownership status for each UI terminal.
    pub phases: State<HashMap<TerminalId, RemotePhase>>,
    /// UI terminals whose server sessions should survive local panel cleanup.
    pub preserved: State<HashSet<TerminalId>>,
    /// Latest server-reported row and column counts for each UI terminal.
    pub grids: State<HashMap<TerminalId, (u16, u16)>>,
    /// Most recent output receipt time for each UI terminal.
    pub activity: RefCell<HashMap<TerminalId, Instant>>,
    /// Window-scoped incoming workspace message task, cancelled on disconnect.
    pub(crate) control_task: RefCell<Option<TaskHandle>>,
    maintenance_task: RefCell<Option<TaskHandle>>,
    /// Workspace reducer dispatcher and last applied server response version.
    pub(crate) workspace: State<Option<WorkspaceClient>>,
    /// Explicit split requests waiting for their new PTY session IDs.
    pub(crate) pending_splits: State<HashMap<TerminalId, PendingSplit>>,
    /// Server session ID and working directory associated with each UI terminal.
    metadata: RefCell<HashMap<TerminalId, (String, PathBuf)>>,
    /// Event-pump task handles indexed by UI terminal for explicit cleanup.
    pumps: RefCell<HashMap<TerminalId, TaskHandle>>,
    /// Command senders used to control each UI terminal's server session.
    commands: RefCell<HashMap<TerminalId, async_channel::Sender<StreamCommand>>>,
}

impl PartialEq for WorkspaceBackend {
    /// Compares backends by their shared authenticated connection.
    fn eq(&self, other: &Self) -> bool {
        self.connection == other.connection
    }
}

impl WorkspaceBackend {
    /// Initializes terminal state, cached workspace files, and the persistence worker.
    fn new(connection: Connection, files: Map<String, Value>) -> Rc<Self> {
        let (writes, receiver) = async_channel::bounded::<(String, Value)>(64);
        let errors = State::create_global(None);
        let mut worker_errors = errors;
        let worker_connection = connection.clone();
        spawn_in_window(async move {
            while let Ok((name, value)) = receiver.recv().await {
                if let Err(error) = worker_connection.save_workspace_file(&name, value).await {
                    worker_errors.set(Some(error));
                }
            }
        });
        Rc::new(Self {
            connection,
            files: RefCell::new(files),
            writes,
            errors,
            phases: State::create_global(HashMap::new()),
            preserved: State::create_global(HashSet::new()),
            grids: State::create_global(HashMap::new()),
            activity: RefCell::new(HashMap::new()),
            control_task: RefCell::new(None),
            maintenance_task: RefCell::new(None),
            workspace: State::create_global(None),
            pending_splits: State::create_global(HashMap::new()),
            metadata: RefCell::new(HashMap::new()),
            pumps: RefCell::new(HashMap::new()),
            commands: RefCell::new(HashMap::new()),
        })
    }

    /// Dispatches an action in window scope so component unmounts do not cancel it.
    pub(crate) fn dispatch(&self, action: AppAction) -> bool {
        let Some(mut client) = *self.workspace.peek() else {
            return false;
        };
        spawn_in_window(async move {
            client.radio.async_apply(action);
        });
        true
    }

    /// Dispatches registration for a new tab or split after its server session connects.
    pub(crate) fn register_terminal(&self, terminal_id: TerminalId) {
        let Some(client) = *self.workspace.peek() else {
            return;
        };
        let action = client
            .station
            .peek()
            .terminal_registration_action(self, terminal_id);
        match action {
            Ok(Some(action)) => {
                self.dispatch(action);
            }
            Ok(None) => {}
            Err(error) => {
                let mut errors = self.errors;
                errors.set(Some(error));
            }
        }
    }

    /// Reads a workspace document from the local cache.
    pub fn load(&self, name: &str) -> Option<Value> {
        self.files.borrow().get(name).cloned()
    }

    /// Updates the cached document and queues its server persistence request.
    pub fn save(&self, name: &str, value: Value) {
        self.files
            .borrow_mut()
            .insert(name.to_owned(), value.clone());
        if self.writes.try_send((name.to_owned(), value)).is_err() {
            let mut errors = self.errors;
            errors.set(Some(
                "Workspace save queue is busy. Changes remain in this client".into(),
            ));
        }
    }

    /// Takes the latest workspace error for display by the UI.
    pub fn error(&self) -> Option<String> {
        let mut errors = self.errors;
        errors.write().take()
    }

    /// Toggles whether a controlled terminal keeps its server size instead of fitting the panel.
    pub fn toggle_preserve(&self, id: TerminalId) {
        if self.phases.peek().get(&id) == Some(&RemotePhase::Observing) {
            return;
        }
        let mut preserved = self.preserved;
        let was_preserved = preserved.peek().contains(&id);
        if was_preserved {
            preserved.write().remove(&id);
        } else {
            preserved.write().insert(id);
        }
    }

    /// Requests terminal ownership and marks the UI as awaiting takeover.
    pub fn take_control(&self, id: TerminalId) {
        let sender = self.commands.borrow().get(&id).cloned();
        let result = sender
            .ok_or_else(|| "Terminal connection is unavailable".to_owned())
            .and_then(|sender| {
                sender
                    .try_send(StreamCommand::TakeControl)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(()) => {
                let mut phases = self.phases;
                phases.write().insert(id, RemotePhase::TakingControl);
            }
            Err(error) => {
                let mut errors = self.errors;
                errors.set(Some(format!("Could not request terminal control: {error}")));
            }
        }
    }

    /// Returns the server-reported working directory for a UI terminal.
    pub fn cwd(&self, id: TerminalId) -> Option<PathBuf> {
        self.metadata
            .borrow()
            .get(&id)
            .map(|(_, path)| path.clone())
    }

    /// Maps a UI terminal ID to its server PTY session ID.
    pub fn session_id(&self, id: TerminalId) -> Option<String> {
        self.metadata.borrow().get(&id).map(|(id, _)| id.clone())
    }

    /// Cancels the terminal's event pump and removes local tracking without killing the PTY.
    pub fn detach(&self, id: TerminalId) {
        if let Some(task) = self.pumps.borrow_mut().remove(&id) {
            task.try_cancel();
        }
        self.commands.borrow_mut().remove(&id);
        self.metadata.borrow_mut().remove(&id);
        let mut pending = self.pending_splits;
        pending.write().remove(&id);
        self.activity.borrow_mut().remove(&id);
    }

    /// Requests termination of the terminal's server PTY and records any failure.
    pub fn terminate(&self, id: TerminalId) {
        if let Some(session_id) = self.session_id(id) {
            let connection = self.connection.clone();
            let mut errors = self.errors;
            spawn_in_window(async move {
                if let Err(error) = connection.terminate(&session_id).await {
                    errors.set(Some(error));
                }
            });
        }
    }
}

#[derive(Clone)]
pub struct WorkspaceContext {
    pub backend: Rc<WorkspaceBackend>,
    pub station: AppStation,
}

impl PartialEq for WorkspaceContext {
    /// Checks whether both contexts share the same backend instance.
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.backend, &other.backend)
    }
}

impl WorkspaceContext {
    /// Creates the workspace backend and its window-owned application state.
    pub fn new(
        connection: Connection,
        files: Map<String, Value>,
        only_active_worktrees_by_default: bool,
    ) -> Rc<Self> {
        let backend = WorkspaceBackend::new(connection, files);
        let config = Config::load();
        let mut state = AppState::new(config.font_size, config.font_family);
        state.backend = Some(backend.clone());
        state.only_active_worktrees_by_default = only_active_worktrees_by_default;
        Rc::new(Self {
            backend,
            station: AppStation::create_global(state),
        })
    }

    pub fn start(&self) {
        WorkspaceClient::start(self.station, self.backend.clone());
        if self.backend.maintenance_task.borrow().is_some() {
            return;
        }
        let backend = self.backend.clone();
        let mut station = self.station;
        let task = spawn_in_window(async move {
            let mut ticks = 0;
            loop {
                async_io::Timer::after(Duration::from_secs(3)).await;
                if let Some(error) = backend.error() {
                    station.write_channel(AppChannel::Tabs).notice = Some(error);
                }
                ticks += 1;
                if ticks == 10 {
                    backend.dispatch(AppAction::RefreshAllWorktrees);
                    ticks = 0;
                }
            }
        });
        *self.backend.maintenance_task.borrow_mut() = Some(task);
    }

    /// Closes control transport, cancels workspace message handling, and clears local tabs.
    pub fn disconnect(&self) {
        self.backend.connection.disconnect_control();
        let mut workspace = self.backend.workspace;
        workspace.set(None);
        let mut pending = self.backend.pending_splits;
        pending.write().clear();
        if let Some(task) = self.backend.control_task.borrow_mut().take() {
            task.try_cancel();
        }
        if let Some(task) = self.backend.maintenance_task.borrow_mut().take() {
            task.try_cancel();
        }
        let mut station = self.station;
        let mut state = station.write_channel(AppChannel::Tabs);
        state.tabs.clear();
    }
}

#[derive(Clone)]
pub struct BackendContext(pub Rc<WorkspaceBackend>);

impl BackendContext {
    /// Looks up the current server backend without creating a reactive subscription.
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}

/// Returns the backend provided by the current server workspace.
pub fn current_backend() -> Option<Rc<WorkspaceBackend>> {
    BackendContext::get().map(|context| context.0)
}

#[derive(PartialEq)]
pub struct ServerWorkspace {
    pub workspace: Rc<WorkspaceContext>,
    pub child: Element,
}

impl Component for ServerWorkspace {
    /// Keeps each connected workspace mounted under a stable backend-specific identity.
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&Rc::as_ptr(&self.workspace))
    }

    /// Provides workspace context and starts incoming control-message handling for the app.
    fn render(&self) -> impl IntoElement {
        let context_backend = self.workspace.backend.clone();
        use_provide_context(move || BackendContext(context_backend));
        let station = self.workspace.station;
        use_provide_context(move || station);
        use_hook(|| self.workspace.start());
        self.child.clone()
    }
}

struct ServerPtyBackend {
    commands: Rc<RefCell<Option<async_channel::Sender<StreamCommand>>>>,
    output: Rc<RefCell<Option<TerminalOutput>>>,
    replaying: Rc<Cell<bool>>,
    applying_size: Rc<Cell<bool>>,
    observing: Rc<Cell<bool>>,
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
        if self.replaying.get() || self.observing.get() {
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

        if self.replaying.get() || self.observing.get() || self.preserved.peek().contains(&self.id)
        {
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
    let replaying = Rc::new(Cell::new(true));
    let observing = Rc::new(Cell::new(false));
    let applying_size = Rc::new(Cell::new(false));
    let viewport = Rc::new(Cell::new((24, 80)));
    let sent_size = Rc::new(Cell::new(None));
    let (measured_sender, measured_receiver) = async_channel::bounded(1);
    let handle = TerminalHandle::new(
        id,
        ServerPtyBackend {
            commands: commands.clone(),
            output: output.clone(),
            replaying: replaying.clone(),
            observing: observing.clone(),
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
                            replaying.set(false);
                            phases.write().insert(
                                id,
                                if observing.get() {
                                    RemotePhase::Observing
                                } else {
                                    RemotePhase::Ready
                                },
                            );
                            if !observing.get() {
                                sent_size.set(None);
                                let size = viewport.get();
                                worker_handle.resize(size.0, size.1);
                            }
                        }
                        StreamEvent::ControlChanged(controlling) => {
                            let was_observing = observing.replace(!controlling);
                            let mut preserved = backend.preserved;
                            if controlling && was_observing {
                                preserved.write().remove(&id);
                            } else if !controlling {
                                preserved.write().insert(id);
                            }
                            if !replaying.get() {
                                phases.write().insert(
                                    id,
                                    if controlling {
                                        RemotePhase::Ready
                                    } else {
                                        RemotePhase::Observing
                                    },
                                );
                                if controlling {
                                    sent_size.set(None);
                                    let size = viewport.get();
                                    worker_handle.resize(size.0, size.1);
                                }
                            }
                        }
                        StreamEvent::Disconnected(error) => {
                            replaying.set(true);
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
