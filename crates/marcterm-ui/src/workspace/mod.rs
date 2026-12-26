mod modals;
mod persistence;
mod projects;
pub mod state;
mod stream;
mod terminal;

pub use modals::ModalHost;
pub use persistence::RecentProject;
pub use terminal::{ProgramIcon, TerminalProgress, TerminalStatus, TerminalSurface};

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::prelude::*;
use freya::terminal::*;
use marcterm_client::{Connection, RequestError, StreamCommand, WorkspaceResponse};
use marcterm_protocol::{LaunchAgentRequest, TabId};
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
    pub(crate) local_agent_launches: RefCell<HashSet<TabId>>,
    pub agent_shell_fallbacks: State<HashSet<TerminalId>>,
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
            local_agent_launches: RefCell::default(),
            agent_shell_fallbacks: State::create_global(HashSet::new()),
            metadata: RefCell::new(HashMap::new()),
            pumps: RefCell::new(HashMap::new()),
            commands: RefCell::new(HashMap::new()),
        })
    }

    pub async fn launch_agent(&self, request: &LaunchAgentRequest) -> Result<(), RequestError> {
        let control = self.connection.control().await;
        let changes = control.subscribe();
        let epoch = changes.borrow().epoch;
        self.local_agent_launches
            .borrow_mut()
            .insert(request.panel_id);
        match self.connection.launch_agent(request).await {
            Ok(document) => {
                let current = changes.borrow();
                if current.connected && current.epoch == epoch {
                    self.dispatch(AppAction::WorkspaceUpdated(WorkspaceResponse {
                        epoch,
                        document,
                    }));
                }
                Ok(())
            }
            Err(error) => {
                if !error.is_ambiguous_agent_launch() {
                    self.local_agent_launches
                        .borrow_mut()
                        .remove(&request.panel_id);
                }
                Err(error)
            }
        }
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
        let mut fallbacks = self.agent_shell_fallbacks;
        if fallbacks.peek().contains(&id) {
            fallbacks.write().remove(&id);
        }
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
            loop {
                async_io::Timer::after(Duration::from_secs(3)).await;
                if let Some(error) = backend.error() {
                    station.write_channel(AppChannel::Tabs).notice = Some(error);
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
        {
            let mut state = station.write_channel(AppChannel::Tabs);
            state.backend = None;
            state.tabs.clear();
        }
        station.write_channel(AppChannel::Bots).bots = Default::default();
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
