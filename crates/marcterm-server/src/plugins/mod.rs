mod routes;
mod storage;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures::FutureExt;
use futures::future::BoxFuture;
use marcterm_protocol::{TabId, WorkspaceCommand, WorkspacePanel, WorkspaceTab};
use marcterm_vm::{Host, HostRequest, PluginSpec, PluginVm};
use serde_json::{Value, json};

use crate::api::{ServerState, ServerStateInner};
use crate::auth::random_id;
use crate::plugins::storage::PluginStorage;
use crate::sessions::CreateSession;
use crate::workspace::SharedLayout;
use crate::workspaces::SessionState;

pub(crate) use routes::{protected_routes, reporting_routes};

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub(crate) struct Reporter {
    pub(crate) plugin: String,
    pub(crate) session_id: String,
    pub(crate) workspace_session_id: String,
}

pub(crate) struct Plugins {
    vm: Mutex<Option<PluginVm>>,
    initialization: tokio::sync::Mutex<bool>,
    pub(crate) observe_processes: AtomicBool,
    pub(crate) storage: Arc<PluginStorage>,
    pub(crate) reporters: tokio::sync::Mutex<BTreeMap<String, Reporter>>,
    ids: Mutex<Vec<String>>,
    endpoint: Mutex<Option<String>>,
    pub(crate) reporting: Arc<tokio::sync::Semaphore>,
}

impl Plugins {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self {
            vm: Mutex::new(None),
            initialization: tokio::sync::Mutex::new(false),
            observe_processes: AtomicBool::new(false),
            storage: Arc::new(PluginStorage::new(directory.join("plugins"))),
            reporters: tokio::sync::Mutex::new(BTreeMap::new()),
            ids: Mutex::new(Vec::new()),
            endpoint: Mutex::new(None),
            reporting: Arc::new(tokio::sync::Semaphore::new(16)),
        }
    }

    pub(crate) fn vm(&self) -> Result<Option<PluginVm>, String> {
        Ok(self
            .vm
            .lock()
            .map_err(|_| "Plugin runtime unavailable")?
            .clone())
    }

    pub(crate) async fn environment(
        &self,
    ) -> Result<(Vec<(String, String)>, BTreeMap<String, String>), String> {
        let ids = self
            .ids
            .lock()
            .map_err(|_| "Plugin configuration unavailable")?
            .clone();
        let endpoint = self
            .endpoint
            .lock()
            .map_err(|_| "Plugin endpoint unavailable")?
            .clone();
        let mut tokens = BTreeMap::new();
        for id in ids {
            tokens.insert(id, random_id());
        }
        let mut environment = Vec::new();
        if let Some(endpoint) = endpoint {
            environment.push((
                "MARCTERM_PLUGIN_ENDPOINT".into(),
                format!("{endpoint}/api/plugins/report"),
            ));
            environment.push((
                "MARCTERM_PLUGIN_TOKENS".into(),
                serde_json::to_string(&tokens).map_err(|error| error.to_string())?,
            ));
        }
        Ok((environment, tokens))
    }

    pub(crate) async fn hook(&self, context: Value) -> Result<Value, String> {
        match self.vm()? {
            Some(vm) => tokio::time::timeout(
                CALLBACK_TIMEOUT,
                vm.hook("terminal.creating".into(), context),
            )
            .await
            .map_err(|_| "Plugin creation hook timed out".to_owned())?,
            None => Ok(context),
        }
    }

    pub(crate) async fn event(&self, name: &str, context: Value) {
        let result = match self.vm() {
            Ok(Some(vm)) => {
                tokio::time::timeout(CALLBACK_TIMEOUT, vm.event(name.to_owned(), context))
                    .await
                    .map_err(|_| "Plugin event timed out".to_owned())
                    .and_then(|result| result)
            }
            Ok(None) => return,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            tracing::warn!(event = name, %error, "Plugin callback failed");
        }
    }

    pub(crate) async fn remove_reporters(&self, session_id: &str) {
        self.reporters
            .lock()
            .await
            .retain(|_, reporter| reporter.session_id != session_id);
    }

    pub(crate) async fn shutdown(&self) {
        let vm = self.vm.lock().ok().and_then(|mut vm| vm.take());
        if let Some(vm) = vm {
            vm.shutdown().await;
        }
        self.storage.flush().await;
        self.reporters.lock().await.clear();
    }
}

struct ServerHost {
    state: Weak<ServerStateInner>,
    executor: tokio::runtime::Handle,
}

struct HostOperation {
    task: tokio::task::JoinHandle<Result<Value, String>>,
    cancel_on_drop: bool,
}

impl Drop for HostOperation {
    fn drop(&mut self) {
        if self.cancel_on_drop {
            self.task.abort();
        }
    }
}

impl Host for ServerHost {
    fn request(
        &self,
        plugin: String,
        request: HostRequest,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let state = self.state.upgrade();
        let cancel_on_drop = !matches!(&request, HostRequest::OpenPanel { .. });
        let task = self.executor.spawn(async move {
            let state = ServerState::from_inner(state.ok_or("Plugin host has stopped")?);
            match request {
                HostRequest::StorageGet { key } => state.plugins.storage.get(plugin, key).await,
                HostRequest::StorageSet { key, value } => {
                    state
                        .plugins
                        .storage
                        .write(plugin, key, Some(value))
                        .await?;
                    Ok(Value::Null)
                }
                HostRequest::StorageDelete { key } => {
                    state.plugins.storage.write(plugin, key, None).await?;
                    Ok(Value::Null)
                }
                HostRequest::OpenPanel {
                    workspace_session_id,
                    command,
                    cwd,
                } => {
                    let state = state
                        .session_state(&workspace_session_id)
                        .await
                        .map_err(|error| error.1)?;
                    let request = CreateSession {
                        shell: None,
                        cwd,
                        rows: 24,
                        columns: 80,
                    };
                    let session = state
                        .create_terminal(request, Some(command), None)
                        .await
                        .map_err(|error| error.1)?;
                    let info = session.info()?;
                    let tab = WorkspaceTab {
                        id: TabId::new(),
                        worktree: None,
                        custom_title: None,
                        group: None,
                        active_leaf: 0,
                        layout: WorkspacePanel::Leaf {
                            cwd: Some(info.cwd.clone()),
                            session_id: info.id.clone(),
                        },
                    };
                    if let Err(error) = SharedLayout::command(
                        &state,
                        WorkspaceCommand::OpenTab { project: None, tab },
                    )
                    .await
                    {
                        let _ = state.close_terminal(&info.id).await;
                        return Err(error.1);
                    }
                    let key = state.layout.lock().await.panel_key(&info.id);
                    Ok(json!({ "session_id": info.id, "panel_key": key, "cwd": info.cwd }))
                }
            }
        });
        let mut operation = HostOperation {
            task,
            cancel_on_drop,
        };
        async move {
            (&mut operation.task)
                .await
                .map_err(|error| error.to_string())?
        }
        .boxed()
    }
}

impl ServerState {
    pub async fn initialize_plugins(
        &self,
        directory: Option<PathBuf>,
        endpoint: Option<String>,
    ) -> Result<(), String> {
        let mut initialized = self.plugins.initialization.lock().await;
        if *initialized {
            return Err("Server plugins have already been initialized".into());
        }
        self.load_workspace_sessions().await?;
        *self
            .plugins
            .endpoint
            .lock()
            .map_err(|_| "Plugin endpoint unavailable")? = endpoint;
        let explicit = directory.is_some();
        let root = match directory {
            Some(directory) => directory,
            None => dirs::config_dir()
                .ok_or("Cannot determine plugin configuration directory, use --plugins-dir")?
                .join("marcterm/plugins"),
        };
        let specs = match tokio::fs::metadata(&root).await {
            Ok(metadata) if metadata.is_dir() => {
                let canonical_root = tokio::fs::canonicalize(&root)
                    .await
                    .map_err(|error| error.to_string())?;
                let bootstrap_path = tokio::fs::canonicalize(root.join("init.lua"))
                    .await
                    .map_err(|error| format!("Cannot load {}: {error}", root.display()))?;
                if !bootstrap_path.starts_with(&canonical_root) {
                    return Err("Plugin bootstrap must remain inside its source directory".into());
                }
                if tokio::fs::metadata(&bootstrap_path)
                    .await
                    .map_err(|error| error.to_string())?
                    .len()
                    > 1024 * 1024
                {
                    return Err("Plugin bootstrap exceeds size limit".into());
                }
                let bootstrap = tokio::fs::read_to_string(bootstrap_path)
                    .await
                    .map_err(|error| format!("Cannot load {}: {error}", root.display()))?;
                Self::plugin_specs(bootstrap).await?
            }
            Err(error) if !explicit && error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            _ => return Err(format!("Invalid plugin directory {}", root.display())),
        };
        if specs.len() > 32 {
            return Err("At most 32 plugins may be enabled".into());
        }
        for spec in &specs {
            PluginStorage::validate_id(&spec.id)?;
        }
        *self
            .plugins
            .ids
            .lock()
            .map_err(|_| "Plugin configuration unavailable")? =
            specs.iter().map(|spec| spec.id.clone()).collect();
        if !specs.is_empty() {
            let host = Arc::new(ServerHost {
                state: self.downgrade(),
                executor: tokio::runtime::Handle::current(),
            });
            let vm = PluginVm::start(root, specs, host).await?;
            self.plugins.observe_processes.store(
                vm.observes("terminal.process_changed".into()).await?,
                Ordering::Release,
            );
            *self
                .plugins
                .vm
                .lock()
                .map_err(|_| "Plugin runtime unavailable")? = Some(vm);
        }
        self.plugins.event("server.ready", json!({})).await;
        self.recover_workspace_sessions().await?;
        *initialized = true;
        Ok(())
    }

    async fn plugin_specs(source: String) -> Result<Vec<PluginSpec>, String> {
        tokio::task::spawn_blocking(move || PluginVm::parse_bootstrap(&source))
            .await
            .map_err(|error| error.to_string())?
    }
}

impl SessionState {
    pub(crate) async fn plugin_event(&self, name: &str, id: &str) {
        let key = self.layout.lock().await.panel_key(id);
        self.plugins
            .event(
                name,
                json!({ "session_id": id, "panel_key": key, "workspace_session_id": self.info.id }),
            )
            .await;
    }
}
