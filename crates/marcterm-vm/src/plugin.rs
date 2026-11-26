use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashSet},
    path::{Component, Path, PathBuf},
    rc::Rc,
    task::{Context, Poll},
};

use futures::{future::poll_fn, task::noop_waker_ref};
use mlua::{
    ChunkMode, Error, FromLuaMulti, Function, HookTriggers, IntoLuaMulti, Lua, LuaOptions,
    LuaSerdeExt, SerializeOptions, StdLib, Table, Value as LuaValue, VmState,
};
use serde::Deserialize;
use serde_json::Value;

use crate::{ActionInfo, HostRequest, PluginSpec, SharedHost};

const MEMORY_LIMIT: usize = 16 * 1024 * 1024;
const SOURCE_LIMIT: u64 = 1024 * 1024;
const INSTRUCTION_LIMIT: u64 = 1_000_000;

type Budget = Rc<Cell<u64>>;
type ActiveBudget = Rc<Cell<Option<Budget>>>;

#[derive(Clone, Copy, Default)]
enum CallbackScope {
    #[default]
    Normal,
    Creating,
    Reporting,
}

impl CallbackScope {
    fn open_panel_error(self) -> Option<&'static str> {
        match self {
            Self::Normal => None,
            Self::Creating => Some("open_panel is forbidden inside terminal.creating hooks"),
            Self::Reporting => Some("cannot create terminals from reporting callback"),
        }
    }
}

#[derive(Default)]
struct Callbacks {
    actions: BTreeMap<String, (String, Function)>,
    events: BTreeMap<String, Vec<Function>>,
    hooks: BTreeMap<String, Vec<Function>>,
    message: Option<Function>,
}

pub(crate) struct Plugin {
    pub id: String,
    pub version: Option<String>,
    lua: Lua,
    callbacks: Rc<RefCell<Callbacks>>,
    active_budget: ActiveBudget,
    scope: Rc<Cell<CallbackScope>>,
}

impl Plugin {
    fn new(id: String) -> mlua::Result<Self> {
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH,
            LuaOptions::default(),
        )?;
        lua.set_memory_limit(MEMORY_LIMIT)?;

        for name in [
            "dofile",
            "loadfile",
            "load",
            "collectgarbage",
            "print",
            "setmetatable",
            "getmetatable",
        ] {
            lua.globals().set(name, LuaValue::Nil)?;
        }

        let active_budget: ActiveBudget = Rc::new(Cell::new(None));
        let hook_budget = active_budget.clone();
        lua.set_global_hook(
            HookTriggers::new().every_nth_instruction(1000),
            move |_, _| {
                if let Some(budget) = hook_budget.take() {
                    budget.set(budget.get() + 1000);
                    if budget.get() > INSTRUCTION_LIMIT {
                        hook_budget.set(Some(budget));
                        return Err(Error::runtime("instruction limit exceeded"));
                    }
                    hook_budget.set(Some(budget));
                }
                // Yield rather than throw so Lua pcall cannot swallow the instruction limit.
                Ok(VmState::Yield)
            },
        )?;

        Ok(Self {
            id,
            version: None,
            lua,
            callbacks: Rc::new(RefCell::new(Callbacks::default())),
            active_budget,
            scope: Rc::new(Cell::new(CallbackScope::Normal)),
        })
    }

    pub fn parse_bootstrap(source: &str) -> Result<Vec<PluginSpec>, String> {
        #[derive(Deserialize)]
        struct Bootstrap {
            plugins: Vec<BootstrapPlugin>,
        }

        #[derive(Deserialize)]
        struct BootstrapPlugin {
            id: String,
            entry: PathBuf,
        }

        let mut evaluation = std::pin::pin!(async {
            if source.len() as u64 > SOURCE_LIMIT {
                return Err(Error::runtime("bootstrap source exceeds 1 MiB"));
            }
            let plugin = Self::new("bootstrap".into())?;
            let function = plugin
                .lua
                .load(source)
                .set_name("bootstrap")
                .set_mode(ChunkMode::Text)
                .into_function()?;
            let value = plugin
                .call::<LuaValue>(function, (), CallbackScope::Normal)
                .await?;
            let bootstrap: Bootstrap = plugin.lua.from_value(value)?;
            let mut ids = std::collections::BTreeSet::new();
            bootstrap
                .plugins
                .into_iter()
                .map(|spec| {
                    if spec.id.is_empty() || !ids.insert(spec.id.clone()) {
                        return Err(Error::runtime(format!(
                            "empty or duplicate plugin id: {}",
                            spec.id
                        )));
                    }
                    if spec.entry.as_os_str().is_empty() {
                        return Err(Error::runtime(format!(
                            "plugin {} entry must not be empty",
                            spec.id
                        )));
                    }
                    Ok(PluginSpec {
                        id: spec.id,
                        entry: spec.entry,
                    })
                })
                .collect()
        });
        // Bootstrap has no external awaits, only instruction-budget yields.
        let mut context = Context::from_waker(noop_waker_ref());
        let result = loop {
            if let Poll::Ready(result) = evaluation.as_mut().poll(&mut context) {
                break result;
            }
        };
        result.map_err(|error| format!("plugin bootstrap: {error}"))
    }

    pub async fn load(root: &Path, spec: PluginSpec, host: SharedHost) -> Result<Self, String> {
        let id = spec.id.clone();
        let result = async {
            let mut plugin = Self::new(spec.id)?;
            plugin.install_api(host)?;
            plugin.install_require(root.to_path_buf())?;
            plugin.lua.globals().set("coroutine", LuaValue::Nil)?;

            let entry = Self::confined_path(root, &spec.entry)?;
            let source = Self::read_source(&entry)?;
            let function = plugin
                .lua
                .load(source)
                .set_name(entry.to_string_lossy())
                .set_mode(ChunkMode::Text)
                .into_function()?;
            let metadata = plugin
                .call::<LuaValue>(function, (), CallbackScope::Normal)
                .await?;
            if let LuaValue::Table(metadata) = metadata {
                plugin.version = metadata.get("version")?;
            }

            Ok::<_, Error>(plugin)
        }
        .await;

        result.map_err(|error| format!("plugin {id} load: {error}"))
    }

    fn install_api(&self, host: SharedHost) -> mlua::Result<()> {
        let api = self.lua.create_table()?;
        let callbacks = self.callbacks.clone();
        api.set(
            "action",
            self.lua.create_function(move |_, action: Table| {
                let name: String = action.raw_get("name")?;
                let title: String = action.raw_get("title")?;
                let run: Function = action.raw_get("run")?;
                if name.is_empty() || title.is_empty() {
                    return Err(Error::runtime("action name and title must not be empty"));
                }
                let mut callbacks = callbacks.borrow_mut();
                if callbacks.actions.contains_key(&name) {
                    return Err(Error::runtime(format!("duplicate action {name}")));
                }
                callbacks.actions.insert(name, (title, run));
                Ok(())
            })?,
        )?;

        for (name, is_hook) in [("on", false), ("hook", true)] {
            let callbacks = self.callbacks.clone();
            api.set(
                name,
                self.lua
                    .create_function(move |_, (name, callback): (String, Function)| {
                        let mut callbacks = callbacks.borrow_mut();
                        let registry = if is_hook {
                            &mut callbacks.hooks
                        } else {
                            &mut callbacks.events
                        };
                        registry.entry(name).or_default().push(callback);
                        Ok(())
                    })?,
            )?;
        }

        let callbacks = self.callbacks.clone();
        api.set(
            "on_message",
            self.lua.create_function(move |_, callback: Function| {
                let mut callbacks = callbacks.borrow_mut();
                if callbacks.message.is_some() {
                    return Err(Error::runtime("message callback already registered"));
                }
                callbacks.message = Some(callback);
                Ok(())
            })?,
        )?;

        let storage = self.lua.create_table()?;
        for method in ["get", "set", "delete"] {
            let host = host.clone();
            let plugin = self.id.clone();
            storage.set(
                method,
                self.lua.create_async_function(
                    move |lua, (_, key, value): (Table, String, Option<LuaValue>)| {
                        let host = host.clone();
                        let plugin = plugin.clone();
                        async move {
                            let request = match method {
                                "get" => HostRequest::StorageGet { key },
                                "delete" => HostRequest::StorageDelete { key },
                                _ => HostRequest::StorageSet {
                                    key,
                                    value: Self::storage_value(
                                        &lua,
                                        value.unwrap_or(LuaValue::Nil),
                                    )?,
                                },
                            };
                            let result = host
                                .request(plugin, request)
                                .await
                                .map_err(Error::runtime)?;
                            if result.is_null() {
                                Ok(LuaValue::Nil)
                            } else {
                                lua.to_value(&result)
                            }
                        }
                    },
                )?,
            )?;
        }
        api.set("storage", storage)?;

        let plugin = self.id.clone();
        let scope = self.scope.clone();
        api.set(
            "open_panel",
            self.lua.create_async_function(move |lua, options: Table| {
                let host = host.clone();
                let plugin = plugin.clone();
                let scope = scope.get();
                async move {
                    if let Some(error) = scope.open_panel_error() {
                        return Err(Error::runtime(error));
                    }
                    #[derive(Deserialize)]
                    struct Options {
                        workspace_session_id: String,
                        command: Vec<String>,
                        cwd: Option<PathBuf>,
                    }
                    let options: Options = lua.from_value(LuaValue::Table(options))?;
                    if options.command.is_empty() || options.command[0].is_empty() {
                        return Err(Error::runtime("open_panel command must not be empty"));
                    }
                    let result = host
                        .request(
                            plugin,
                            HostRequest::OpenPanel {
                                workspace_session_id: options.workspace_session_id,
                                command: options.command,
                                cwd: options.cwd,
                            },
                        )
                        .await
                        .map_err(Error::runtime)?;
                    lua.to_value(&result)
                }
            })?,
        )?;
        self.lua.globals().set("marcterm", api)
    }

    fn storage_value(lua: &Lua, value: LuaValue) -> mlua::Result<Value> {
        Self::validate_storage_value(&value, 0, &mut HashSet::new())?;
        lua.from_value(value)
    }

    fn validate_storage_value(
        value: &LuaValue,
        depth: usize,
        ancestors: &mut HashSet<usize>,
    ) -> mlua::Result<()> {
        if depth > 64 {
            return Err(Error::runtime("storage value exceeds nesting limit"));
        }
        match value {
            LuaValue::Nil | LuaValue::Boolean(_) | LuaValue::Integer(_) | LuaValue::String(_) => {
                Ok(())
            }
            LuaValue::Number(number) if number.is_finite() => Ok(()),
            value if value.is_null() => Ok(()),
            LuaValue::Table(table) => {
                let identity = table.to_pointer() as usize;
                if !ancestors.insert(identity) {
                    return Err(Error::runtime("cyclic storage value"));
                }
                let mut integer_keys = 0;
                let mut string_keys = 0;
                let mut largest_index = 0;
                for pair in table.clone().pairs::<LuaValue, LuaValue>() {
                    let (key, value) = pair?;
                    match key {
                        LuaValue::String(_) => string_keys += 1,
                        LuaValue::Integer(index) if index > 0 => {
                            integer_keys += 1;
                            largest_index = largest_index.max(index);
                        }
                        _ => {
                            return Err(Error::runtime(
                                "storage objects require string keys or contiguous array indices",
                            ));
                        }
                    }
                    Self::validate_storage_value(&value, depth + 1, ancestors)?;
                }
                ancestors.remove(&identity);
                if (integer_keys > 0 && string_keys > 0) || largest_index != integer_keys {
                    return Err(Error::runtime(
                        "mixed or sparse storage tables are not supported",
                    ));
                }
                Ok(())
            }
            _ => Err(Error::runtime(
                "storage accepts only JSON-compatible values",
            )),
        }
    }

    fn install_require(&self, root: PathBuf) -> mlua::Result<()> {
        let loader = self.lua.create_function(move |lua, name: String| {
            if name.is_empty()
                || name.split('.').any(|part| {
                    part.is_empty()
                        || !part
                            .chars()
                            .all(|character| character.is_ascii_alphanumeric() || character == '_')
                })
            {
                return Err(Error::runtime("require expects a dotted module name"));
            }
            let path = PathBuf::from(name.replace('.', "/")).with_extension("lua");
            let path = Self::confined_path(&root, &path)?;
            let source = Self::read_source(&path)?;
            lua.load(source)
                .set_name(path.to_string_lossy())
                .set_mode(ChunkMode::Text)
                .into_function()
        })?;
        // Execute modules on the caller's coroutine so host awaits share its callback budget.
        let require: Function = self
            .lua
            .load(
                r#"
            local loader = ...
            local loaded, loading = {}, {}
            local pcall, error = pcall, error
            return function(name)
                if loaded[name] ~= nil then return loaded[name] end
                if loading[name] then error('module already loading: '..name) end
                loading[name] = true
                local ok, result = pcall(function() return loader(name)() end)
                loading[name] = nil
                if not ok then error(result) end
                if result == nil then result = true end
                loaded[name] = result
                return result
            end
        "#,
            )
            .call(loader)?;
        self.lua.globals().set("require", require)
    }

    fn confined_path(root: &Path, path: &Path) -> mlua::Result<PathBuf> {
        if path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        {
            return Err(Error::runtime("parent paths are not allowed"));
        }
        let path = root.join(path).canonicalize().map_err(Error::external)?;
        if !path.starts_with(root) || !path.is_file() {
            return Err(Error::runtime("plugin path must be a file inside root"));
        }
        Ok(path)
    }

    fn read_source(path: &Path) -> mlua::Result<Vec<u8>> {
        use std::io::Read;

        let mut source = Vec::new();
        std::fs::File::open(path)
            .map_err(Error::external)?
            .take(SOURCE_LIMIT + 1)
            .read_to_end(&mut source)
            .map_err(Error::external)?;
        if source.len() as u64 > SOURCE_LIMIT {
            return Err(Error::runtime("Lua source exceeds 1 MiB"));
        }
        Ok(source)
    }

    async fn call<R: FromLuaMulti>(
        &self,
        function: Function,
        args: impl IntoLuaMulti,
        scope: CallbackScope,
    ) -> mlua::Result<R> {
        let mut future = Box::pin(function.call_async::<R>(args));
        let budget = Rc::new(Cell::new(0));
        poll_fn(|task_context| {
            self.active_budget.set(Some(budget.clone()));
            self.scope.set(scope);
            let result = future.as_mut().poll(task_context);
            self.active_budget.set(None);
            self.scope.set(CallbackScope::Normal);
            if budget.get() >= INSTRUCTION_LIMIT {
                Poll::Ready(Err(Error::runtime("instruction limit exceeded")))
            } else {
                result
            }
        })
        .await
    }

    pub fn observes(&self, name: &str) -> bool {
        self.callbacks.borrow().events.contains_key(name)
    }

    pub fn actions(&self) -> Vec<ActionInfo> {
        self.callbacks
            .borrow()
            .actions
            .iter()
            .map(|(name, (title, _))| ActionInfo {
                plugin: self.id.clone(),
                name: name.clone(),
                title: title.clone(),
            })
            .collect()
    }

    fn context_value(&self, value: &Value) -> mlua::Result<LuaValue> {
        self.lua.to_value_with(
            value,
            SerializeOptions::new()
                .serialize_none_to_null(false)
                .serialize_unit_to_null(false),
        )
    }

    pub async fn invoke(&self, name: &str, context: Value, args: Value) -> Result<Value, String> {
        let function = self
            .callbacks
            .borrow()
            .actions
            .get(name)
            .map(|(_, function)| function.clone())
            .ok_or_else(|| format!("plugin {} action {name}: not registered", self.id))?;
        let result = async {
            let result = self
                .call::<LuaValue>(
                    function,
                    (self.context_value(&context)?, self.context_value(&args)?),
                    CallbackScope::Normal,
                )
                .await?;
            self.lua.from_value(result)
        }
        .await;
        result.map_err(|error: Error| format!("plugin {} action {name}: {error}", self.id))
    }

    pub async fn event(&self, name: &str, context: &Value) -> Result<(), String> {
        let functions = self
            .callbacks
            .borrow()
            .events
            .get(name)
            .cloned()
            .unwrap_or_default();
        let mut failures = Vec::new();
        for function in functions {
            let result = async {
                self.call::<()>(
                    function,
                    self.context_value(context)?,
                    CallbackScope::Normal,
                )
                .await
            }
            .await;
            if let Err(error) = result {
                failures.push(format!("plugin {} event {name}: {error}", self.id));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("\n"))
        }
    }

    pub async fn hook(&self, name: &str, context: &Value) -> Result<Value, String> {
        let functions = self
            .callbacks
            .borrow()
            .hooks
            .get(name)
            .cloned()
            .unwrap_or_default();
        let result = async {
            let context = self.context_value(context)?;
            if !matches!(context, LuaValue::Table(_)) {
                return Err(Error::runtime("hook context must be an object"));
            }
            for function in functions {
                self.call::<()>(
                    function,
                    context.clone(),
                    if name == "terminal.creating" {
                        CallbackScope::Creating
                    } else {
                        CallbackScope::Normal
                    },
                )
                .await?;
            }
            self.lua.from_value(context)
        }
        .await;
        result.map_err(|error: Error| format!("plugin {} hook {name}: {error}", self.id))
    }

    pub async fn message(&self, context: Value, payload: Value) -> Result<Value, String> {
        let function = self
            .callbacks
            .borrow()
            .message
            .clone()
            .ok_or_else(|| format!("plugin {} message: not registered", self.id))?;
        let result = async {
            let result = self
                .call::<LuaValue>(
                    function,
                    (self.context_value(&context)?, self.lua.to_value(&payload)?),
                    CallbackScope::Reporting,
                )
                .await?;
            self.lua.from_value(result)
        }
        .await;
        result.map_err(|error: Error| format!("plugin {} message: {error}", self.id))
    }
}
