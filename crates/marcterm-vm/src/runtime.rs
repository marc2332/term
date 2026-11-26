use std::{collections::BTreeMap, path::PathBuf, rc::Rc, sync::Arc};

use async_channel::{Receiver, Sender};
use futures::{
    FutureExt, StreamExt, channel::oneshot, future::LocalBoxFuture, stream::FuturesUnordered,
};
use serde_json::Value;

use crate::{ActionInfo, Host, PluginInfo, PluginSpec, plugin::Plugin};

const MAILBOX_CAPACITY: usize = 64;
const MAX_IN_FLIGHT: usize = 32;

enum Operation {
    Plugins,
    Actions,
    Observes {
        name: String,
    },
    Invoke {
        plugin: String,
        name: String,
        context: Value,
        args: Value,
    },
    Event {
        name: String,
        context: Value,
    },
    Hook {
        name: String,
        context: Value,
    },
    Message {
        plugin: String,
        context: Value,
        payload: Value,
    },
}

enum Output {
    Plugins(Vec<PluginInfo>),
    Actions(Vec<ActionInfo>),
    Value(Value),
    Done,
}

struct Dispatch {
    operation: Operation,
    reply: oneshot::Sender<Result<Output, String>>,
}

/// A thread-safe handle to isolated Lua states on one dedicated executor thread.
///
/// Dispatches interleave at async yield points. At most 32 dispatches run concurrently.
/// A full mailbox or exhausted dispatch capacity returns an error instead of waiting,
/// so reentrant host calls cannot deadlock on runtime backpressure.
#[derive(Clone)]
pub struct PluginVm {
    mailbox: Sender<Dispatch>,
    stop: Sender<()>,
    finished: Receiver<()>,
}

impl PluginVm {
    /// Evaluates a restricted, bounded Lua bootstrap returning `{ plugins = { { id, entry } } }`.
    /// Paths are validated against the filesystem root when `start` loads the plugins.
    pub fn parse_bootstrap(source: &str) -> Result<Vec<PluginSpec>, String> {
        Plugin::parse_bootstrap(source)
    }

    pub async fn start(
        root: PathBuf,
        specs: Vec<PluginSpec>,
        host: Arc<dyn Host>,
    ) -> Result<Self, String> {
        let (mailbox, receiver) = async_channel::bounded(MAILBOX_CAPACITY);
        let (stop, stopping) = async_channel::bounded(1);
        let (finished_sender, finished) = async_channel::bounded::<()>(1);
        let (mut ready_sender, ready) = oneshot::channel();
        std::thread::Builder::new()
            .name("marcterm-vm".into())
            .spawn(move || {
                let _finished_sender = finished_sender;
                futures::executor::block_on(async move {
                    let loading = Self::load(root, specs, host).fuse();
                    futures::pin_mut!(loading);
                    let plugins = futures::select_biased! {
                        _ = ready_sender.cancellation().fuse() => return,
                        result = loading => result,
                    };
                    match plugins {
                        Ok(plugins) => {
                            if ready_sender.send(Ok(())).is_ok() {
                                Self::run(Rc::new(plugins), receiver, stopping).await;
                            }
                        }
                        Err(error) => {
                            let _ = ready_sender.send(Err(error));
                        }
                    }
                });
            })
            .map_err(|error| format!("start plugin executor: {error}"))?;

        ready
            .await
            .map_err(|_| "plugin executor stopped during startup".to_string())??;
        Ok(Self {
            mailbox,
            stop,
            finished,
        })
    }

    async fn load(
        root: PathBuf,
        specs: Vec<PluginSpec>,
        host: Arc<dyn Host>,
    ) -> Result<Vec<Plugin>, String> {
        let root = root
            .canonicalize()
            .map_err(|error| format!("plugin root: {error}"))?;
        if !root.is_dir() {
            return Err("plugin root must be a directory".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        for spec in &specs {
            if spec.id.is_empty() || !ids.insert(&spec.id) {
                return Err(format!("empty or duplicate plugin id: {}", spec.id));
            }
        }
        let mut plugins = Vec::with_capacity(specs.len());
        for spec in specs {
            plugins.push(Plugin::load(&root, spec, host.clone()).await?);
        }
        Ok(plugins)
    }

    async fn run(plugins: Rc<Vec<Plugin>>, mailbox: Receiver<Dispatch>, stop: Receiver<()>) {
        let mut in_flight: FuturesUnordered<LocalBoxFuture<'static, ()>> = FuturesUnordered::new();
        loop {
            futures::select_biased! {
                _ = stop.recv().fuse() => break,
                _ = in_flight.select_next_some() => {},
                dispatch = mailbox.recv().fuse() => {
                    let Ok(mut dispatch) = dispatch else { break };
                    if in_flight.len() >= MAX_IN_FLIGHT {
                        let _ = dispatch.reply.send(Err("plugin runtime dispatch capacity exhausted".into()));
                        continue;
                    }
                    let plugins = plugins.clone();
                    in_flight.push(async move {
                        if dispatch.reply.is_canceled() { return; }
                        let operation = Self::dispatch(&plugins, dispatch.operation).fuse();
                        futures::pin_mut!(operation);
                        futures::select_biased! {
                            _ = dispatch.reply.cancellation().fuse() => {},
                            result = operation => { let _ = dispatch.reply.send(result); }
                        }
                    }.boxed_local());
                },
            }
        }
        // Dropping local futures cancels outstanding host requests before Lua states are freed.
    }

    async fn dispatch(plugins: &[Plugin], operation: Operation) -> Result<Output, String> {
        match operation {
            Operation::Observes { name } => Ok(Output::Value(Value::Bool(
                plugins.iter().any(|plugin| plugin.observes(&name)),
            ))),
            Operation::Plugins => Ok(Output::Plugins(
                plugins
                    .iter()
                    .map(|plugin| PluginInfo {
                        id: plugin.id.clone(),
                        version: plugin.version.clone(),
                    })
                    .collect(),
            )),
            Operation::Actions => Ok(Output::Actions(
                plugins.iter().flat_map(Plugin::actions).collect(),
            )),
            Operation::Invoke {
                plugin,
                name,
                context,
                args,
            } => {
                let plugin = Self::plugin(plugins, &plugin)?;
                plugin.invoke(&name, context, args).await.map(Output::Value)
            }
            Operation::Event { name, context } => {
                let mut failures = Vec::new();
                for plugin in plugins {
                    if let Err(error) = plugin.event(&name, &context).await {
                        failures.push(error);
                    }
                }
                if failures.is_empty() {
                    Ok(Output::Done)
                } else {
                    Err(failures.join("\n"))
                }
            }
            Operation::Hook { name, mut context } => {
                if !context.is_object() {
                    return Err(format!("hook {name}: context must be an object"));
                }
                let mut overrides = BTreeMap::new();
                for plugin in plugins {
                    let next = plugin.hook(&name, &context).await?;
                    for field in ["command", "cwd"] {
                        let next_value = next.get(field).filter(|value| !value.is_null()).cloned();
                        let previous_value =
                            context.get(field).filter(|value| !value.is_null()).cloned();
                        if next_value != previous_value {
                            if let Some((owner, previous)) = overrides.get(field)
                                && previous != &next_value
                            {
                                return Err(format!(
                                    "plugin {} hook {name}: conflicting {field} override with plugin {owner}",
                                    plugin.id
                                ));
                            }
                            overrides.insert(field, (plugin.id.clone(), next_value));
                        }
                    }
                    context = next;
                }
                Ok(Output::Value(context))
            }
            Operation::Message {
                plugin,
                context,
                payload,
            } => Self::plugin(plugins, &plugin)?
                .message(context, payload)
                .await
                .map(Output::Value),
        }
    }

    fn plugin<'a>(plugins: &'a [Plugin], id: &str) -> Result<&'a Plugin, String> {
        plugins
            .iter()
            .find(|plugin| plugin.id == id)
            .ok_or_else(|| format!("plugin {id}: not loaded"))
    }

    async fn request(&self, operation: Operation) -> Result<Output, String> {
        let (reply, result) = oneshot::channel();
        self.mailbox
            .try_send(Dispatch { operation, reply })
            .map_err(|error| format!("plugin runtime unavailable: {error}"))?;
        result
            .await
            .map_err(|_| "plugin runtime stopped".to_string())?
    }

    pub async fn plugins(&self) -> Result<Vec<PluginInfo>, String> {
        match self.request(Operation::Plugins).await? {
            Output::Plugins(plugins) => Ok(plugins),
            _ => Err("Unexpected plugin inventory response".into()),
        }
    }

    pub async fn actions(&self) -> Result<Vec<ActionInfo>, String> {
        match self.request(Operation::Actions).await? {
            Output::Actions(actions) => Ok(actions),
            _ => Err("invalid actions response".into()),
        }
    }

    pub async fn observes(&self, name: String) -> Result<bool, String> {
        match self.request(Operation::Observes { name }).await? {
            Output::Value(Value::Bool(observed)) => Ok(observed),
            _ => Err("invalid event subscription response".into()),
        }
    }

    pub async fn invoke(
        &self,
        plugin: String,
        name: String,
        context: Value,
        args: Value,
    ) -> Result<Value, String> {
        match self
            .request(Operation::Invoke {
                plugin,
                name,
                context,
                args,
            })
            .await?
        {
            Output::Value(value) => Ok(value),
            _ => Err("invalid action response".into()),
        }
    }

    pub async fn event(&self, name: String, context: Value) -> Result<(), String> {
        self.request(Operation::Event { name, context })
            .await
            .map(|_| ())
    }

    /// Mutates context sequentially in spec order, rejecting conflicting command/cwd overrides.
    /// `terminal.creating` callbacks cannot call `marcterm.open_panel`.
    pub async fn hook(&self, name: String, context: Value) -> Result<Value, String> {
        match self.request(Operation::Hook { name, context }).await? {
            Output::Value(value) => Ok(value),
            _ => Err("invalid hook response".into()),
        }
    }

    /// Reporting callbacks cannot call `marcterm.open_panel` to prevent creation recursion.
    pub async fn message(
        &self,
        plugin: String,
        context: Value,
        payload: Value,
    ) -> Result<Value, String> {
        match self
            .request(Operation::Message {
                plugin,
                context,
                payload,
            })
            .await?
        {
            Output::Value(value) => Ok(value),
            _ => Err("invalid message response".into()),
        }
    }

    /// Cancels pending dispatches and waits until the executor has released its Lua states.
    pub async fn shutdown(&self) {
        let _ = self.stop.try_send(());
        let _ = self.finished.recv().await;
    }
}
