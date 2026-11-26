use std::{
    collections::HashMap,
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    task::Poll,
    time::Duration,
};

use futures::{
    FutureExt,
    future::{BoxFuture, join_all, poll_fn},
};
use marcterm_vm::{Host, HostRequest, PluginSpec, PluginVm};
use serde_json::{Value, json};
use tempfile::TempDir;

#[derive(Default)]
struct TestHost {
    storage: Mutex<HashMap<(String, String), Value>>,
    requests: Mutex<Vec<(String, HostRequest)>>,
    vm: Mutex<Option<PluginVm>>,
}

impl Host for TestHost {
    fn request(
        &self,
        plugin: String,
        request: HostRequest,
    ) -> BoxFuture<'static, Result<Value, String>> {
        self.requests
            .lock()
            .unwrap()
            .push((plugin.clone(), request.clone()));
        let result = match request {
            HostRequest::StorageGet { key } => self
                .storage
                .lock()
                .unwrap()
                .get(&(plugin, key))
                .cloned()
                .unwrap_or(Value::Null),
            HostRequest::StorageSet { key, value } => {
                self.storage.lock().unwrap().insert((plugin, key), value);
                Value::Null
            }
            HostRequest::StorageDelete { key } => {
                self.storage.lock().unwrap().remove(&(plugin, key));
                Value::Null
            }
            HostRequest::OpenPanel { command, cwd, .. } => {
                let vm = self.vm.lock().unwrap().clone().unwrap();
                return async move {
                    let context = vm
                        .hook(
                            "terminal.creating".into(),
                            json!({"command":command,"cwd":cwd}),
                        )
                        .await?;
                    Ok(json!({"id":"panel-1","creation":context}))
                }
                .boxed();
            }
        };
        async move {
            let mut yielded = false;
            poll_fn(|cx| {
                if yielded {
                    Poll::Ready(())
                } else {
                    yielded = true;
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
            })
            .await;
            Ok(result)
        }
        .boxed()
    }
}

fn run(future: impl Future<Output = ()> + Send + 'static) {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        futures::executor::block_on(future);
        let _ = sender.send(());
    });
    receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("runtime test timed out or panicked");
}

async fn start(sources: &[(&str, &str)], host: Arc<TestHost>) -> (TempDir, PluginVm) {
    let root = TempDir::new().unwrap();
    let specs = sources
        .iter()
        .map(|(id, source)| {
            let entry = PathBuf::from(format!("{id}.lua"));
            std::fs::write(root.path().join(&entry), source).unwrap();
            PluginSpec {
                id: (*id).into(),
                entry,
            }
        })
        .collect();
    let vm = PluginVm::start(root.path().to_path_buf(), specs, host.clone())
        .await
        .unwrap();
    *host.vm.lock().unwrap() = Some(vm.clone());
    (root, vm)
}

#[test]
fn async_storage_action_event_message_and_isolation() {
    run(async {
        fn assert_handle<T: Clone + Send + Sync>() {}
        assert_handle::<PluginVm>();
        let host = Arc::new(TestHost::default());
        let (_root, vm) = start(
            &[
                (
                    "one",
                    r#"
            assert(marcterm.storage:get('absent') == nil)
            secret = 'one'
            local events = 0
            marcterm.action{name='save',title='Save',run=function(ctx,args)
                marcterm.storage:set('data', {value=args.value, project=ctx.project})
                local saved = marcterm.storage:get('data')
                marcterm.storage:delete('data')
                assert(marcterm.storage:get('data') == nil)
                return saved
            end}
            marcterm.on('changed', function(ctx) events = events + ctx.amount end)
            marcterm.on_message(function(ctx,payload)
                return {events=events, from=ctx.sender, text=payload.text}
            end)
        "#,
                ),
                (
                    "two",
                    r#"
            assert(secret == nil)
            marcterm.action{name='save',title='Other Save',run=function() return 'two' end}
        "#,
                ),
            ],
            host.clone(),
        )
        .await;
        let actions = vm.actions().await.unwrap();
        assert_eq!(
            serde_json::to_value(&actions).unwrap(),
            json!([
                {"plugin":"one","name":"save","title":"Save"},
                {"plugin":"two","name":"save","title":"Other Save"}
            ])
        );
        let result = vm
            .invoke(
                "one".into(),
                "save".into(),
                json!({"project":"project"}),
                json!({"value":42}),
            )
            .await
            .unwrap();
        assert_eq!(result, json!({"value":42,"project":"project"}));
        vm.event("changed".into(), json!({"amount":3}))
            .await
            .unwrap();
        assert_eq!(
            vm.message("one".into(), json!({"sender":"host"}), json!({"text":"hi"}))
                .await
                .unwrap(),
            json!({"events":3,"from":"host","text":"hi"})
        );
        assert!(host.storage.lock().unwrap().is_empty());
        assert!(
            host.requests
                .lock()
                .unwrap()
                .iter()
                .all(|(plugin, _)| plugin == "one")
        );
        assert_eq!(
            vm.invoke("two".into(), "save".into(), json!({}), json!({}))
                .await
                .unwrap(),
            json!("two")
        );
        vm.shutdown().await;
        assert!(vm.actions().await.is_err());
        vm.shutdown().await;
    });
}

#[test]
fn reentrant_creation_hook_awaits_host_and_rejects_recursive_open() {
    run(async {
        let host = Arc::new(TestHost::default());
        let (_root, vm) = start(
            &[(
                "plugin",
                r#"
            marcterm.hook('terminal.creating', function(ctx)
                local ok, err = pcall(function() marcterm.open_panel{workspace_session_id='test-session',command={'recursive'}} end)
                assert(not ok and string.find(tostring(err), 'forbidden'))
                marcterm.storage:set('hook', true)
                ctx.command = {'wrapped', ctx.command[1]}
            end)
            marcterm.action{name='open',title='Open',run=function()
                return marcterm.open_panel{workspace_session_id='test-session',command={'shell'},cwd='/project',ignored='not forwarded'}
            end}
        "#,
            )],
            host.clone(),
        )
        .await;
        let result = vm
            .invoke("plugin".into(), "open".into(), json!({}), json!({}))
            .await
            .unwrap();
        assert_eq!(
            result,
            json!({"id":"panel-1","creation":{"command":["wrapped","shell"],"cwd":"/project"}})
        );
        let requests = host.requests.lock().unwrap().clone();
        assert_eq!(
            requests
                .iter()
                .filter(|(_, request)| matches!(request, HostRequest::OpenPanel { .. }))
                .count(),
            1
        );
        assert_eq!(
            host.storage
                .lock()
                .unwrap()
                .get(&("plugin".into(), "hook".into())),
            Some(&json!(true))
        );
        vm.shutdown().await;
    });
}

#[test]
fn hooks_follow_spec_order_share_context_and_ignore_returns() {
    run(async {
        let (_root, vm) = start(&[("z", r#"
            marcterm.hook('create', function(ctx) ctx.command={'new'}; ctx.order='z'; return {bad=true} end)
            marcterm.hook('create', function(ctx) ctx.order=ctx.order..'z' end)
        "#), ("a", r#"
            marcterm.hook('create', function(ctx) assert(ctx.command[1]=='new'); ctx.command={'new'}; ctx.order=ctx.order..'a' end)
        "#)], Arc::new(TestHost::default())).await;
        assert_eq!(
            vm.hook("create".into(), json!({"command":["original"],"keep":7}))
                .await
                .unwrap(),
            json!({"command":["new"],"keep":7,"order":"zza"})
        );
        assert_eq!(
            vm.hook("absent".into(), json!({"keep":7})).await.unwrap(),
            json!({"keep":7})
        );
        assert!(
            vm.hook("create".into(), json!(1))
                .await
                .unwrap_err()
                .contains("object")
        );
        vm.shutdown().await;
    });
}

#[test]
fn incompatible_command_and_cwd_overrides_are_rejected() {
    run(async {
        let (_root, vm) = start(
            &[
                (
                    "first",
                    r#"
            marcterm.hook('command',function(ctx) ctx.command={'first'} end)
            marcterm.hook('cwd',function(ctx) ctx.cwd='/first' end)
        "#,
                ),
                (
                    "second",
                    r#"
            marcterm.hook('command',function(ctx) ctx.command={'second'} end)
            marcterm.hook('cwd',function(ctx) ctx.cwd='/second' end)
        "#,
                ),
            ],
            Arc::new(TestHost::default()),
        )
        .await;
        for field in ["command", "cwd"] {
            let error = vm
                .hook(field.into(), json!({"command":["shell"],"cwd":"/original"}))
                .await
                .unwrap_err();
            assert!(error.contains(&format!("conflicting {field}")), "{error}");
            assert!(error.contains("first") && error.contains("second"));
        }
        vm.shutdown().await;
    });
}

#[test]
fn callback_errors_identify_plugin_and_operation() {
    run(async {
        let (_root, vm) = start(
            &[(
                "broken",
                r#"
            local function fail() error('deliberate failure') end
            marcterm.action{name='fail',title='Fail',run=fail}
            marcterm.on('bad',fail)
            marcterm.hook('bad',fail)
            marcterm.on_message(fail)
        "#,
            )],
            Arc::new(TestHost::default()),
        )
        .await;
        let errors = [
            (
                vm.invoke("broken".into(), "fail".into(), json!({}), json!({}))
                    .await
                    .unwrap_err(),
                "action fail",
            ),
            (
                vm.event("bad".into(), json!({})).await.unwrap_err(),
                "event bad",
            ),
            (
                vm.hook("bad".into(), json!({})).await.unwrap_err(),
                "hook bad",
            ),
            (
                vm.message("broken".into(), json!({}), json!({}))
                    .await
                    .unwrap_err(),
                "message",
            ),
        ];
        for (error, operation) in errors {
            assert!(
                error.contains("plugin broken")
                    && error.contains(operation)
                    && error.contains("deliberate failure"),
                "{error}"
            );
        }
        assert!(
            vm.invoke("missing".into(), "fail".into(), json!({}), json!({}))
                .await
                .unwrap_err()
                .contains("not loaded")
        );
        assert!(
            vm.invoke("broken".into(), "missing".into(), json!({}), json!({}))
                .await
                .unwrap_err()
                .contains("not registered")
        );
        vm.shutdown().await;
    });
}

#[test]
fn confined_async_require_caches_modules_and_restricts_capabilities() {
    run(async {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("util.lua"),
            "marcterm.storage:set('loaded', true); return {value=42}",
        )
        .unwrap();
        std::fs::write(
            root.path().join("plugin.lua"),
            r#"
            assert(os==nil and io==nil and debug==nil and package==nil and coroutine==nil)
            assert(load==nil and loadfile==nil and dofile==nil)
            local first=require('util')
            assert(first==require('util'))
            for _, name in ipairs({'../escape','/tmp/outside','bad/name','a..b','native.so'}) do
                assert(not pcall(require,name))
            end
            marcterm.action{name='get',title='Get',run=function() return first.value end}
        "#,
        )
        .unwrap();
        let vm = PluginVm::start(
            root.path().into(),
            vec![PluginSpec {
                id: "safe".into(),
                entry: root.path().join("plugin.lua"),
            }],
            Arc::new(TestHost::default()),
        )
        .await
        .unwrap();
        assert_eq!(
            vm.invoke("safe".into(), "get".into(), json!({}), json!({}))
                .await
                .unwrap(),
            json!(42)
        );
        vm.shutdown().await;
    });
}

#[test]
fn external_entries_and_symlink_modules_cannot_escape_root() {
    run(async {
        let root = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        std::fs::write(
            outside.path().join("external.lua"),
            "error('external code executed')",
        )
        .unwrap();
        let error = PluginVm::start(
            root.path().into(),
            vec![PluginSpec {
                id: "escape".into(),
                entry: outside.path().join("external.lua"),
            }],
            Arc::new(TestHost::default()),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("inside root"), "{error}");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("external.lua"),
                root.path().join("external.lua"),
            )
            .unwrap();
            std::fs::write(root.path().join("entry.lua"), "require('external')").unwrap();
            let error = PluginVm::start(
                root.path().into(),
                vec![PluginSpec {
                    id: "escape".into(),
                    entry: "entry.lua".into(),
                }],
                Arc::new(TestHost::default()),
            )
            .await
            .err()
            .unwrap();
            assert!(error.contains("inside root"), "{error}");
        }
    });
}

#[test]
fn cpu_and_memory_limits_fail_callbacks_without_poisoning_vm() {
    run(async {
        let (root, vm) = start(&[("limits", r#"
            marcterm.action{name='loop',title='Loop',run=function() while true do end end}
            marcterm.action{name='caught',title='Caught',run=function() while true do pcall(function() while true do end end) end end}
            marcterm.action{name='module',title='Module',run=function() require('loop') end}
            marcterm.action{name='memory',title='Memory',run=function() return string.rep('x',32*1024*1024) end}
            marcterm.action{name='healthy',title='Healthy',run=function() return 7 end}
        "#)], Arc::new(TestHost::default())).await;
        std::fs::write(root.path().join("loop.lua"), "while true do end").unwrap();
        for name in ["module", "loop", "caught"] {
            let error = vm
                .invoke("limits".into(), name.into(), json!({}), json!({}))
                .await
                .unwrap_err();
            assert!(error.contains("instruction limit"), "{error}");
        }
        let error = vm
            .invoke("limits".into(), "memory".into(), json!({}), json!({}))
            .await
            .unwrap_err();
        assert!(error.contains("memory"), "{error}");
        assert_eq!(
            vm.invoke("limits".into(), "healthy".into(), json!({}), json!({}))
                .await
                .unwrap(),
            json!(7)
        );
        vm.shutdown().await;
    });
}

#[test]
fn cpu_loop_during_load_is_interrupted() {
    run(async {
        let root = TempDir::new().unwrap();
        std::fs::write(root.path().join("loop.lua"), "while true do end").unwrap();
        let error = PluginVm::start(
            root.path().into(),
            vec![PluginSpec {
                id: "loop".into(),
                entry: "loop.lua".into(),
            }],
            Arc::new(TestHost::default()),
        )
        .await
        .err()
        .unwrap();
        assert!(
            error.contains("plugin loop load") && error.contains("instruction limit"),
            "{error}"
        );
    });
}

struct WaitingHost {
    entered: async_channel::Sender<()>,
}

impl Host for WaitingHost {
    fn request(&self, _: String, _: HostRequest) -> BoxFuture<'static, Result<Value, String>> {
        let entered = self.entered.clone();
        async move {
            entered.send(()).await.unwrap();
            futures::future::pending().await
        }
        .boxed()
    }
}

#[test]
fn bounded_dispatch_and_shutdown_cancel_waiting_host_calls() {
    run(async {
        let root = TempDir::new().unwrap();
        std::fs::write(root.path().join("wait.lua"), "marcterm.action{name='wait',title='Wait',run=function() return marcterm.storage:get('wait') end}").unwrap();
        let (entered, receiver) = async_channel::bounded(32);
        let vm = PluginVm::start(
            root.path().into(),
            vec![PluginSpec {
                id: "wait".into(),
                entry: "wait.lua".into(),
            }],
            Arc::new(WaitingHost { entered }),
        )
        .await
        .unwrap();
        let pending = join_all(
            (0..32).map(|_| vm.invoke("wait".into(), "wait".into(), json!({}), json!({}))),
        );
        let probe = async {
            for _ in 0..32 {
                receiver.recv().await.unwrap();
            }
            assert!(
                vm.actions()
                    .await
                    .unwrap_err()
                    .contains("capacity exhausted")
            );
            vm.shutdown().await;
        };
        let (results, ()) = futures::join!(pending, probe);
        assert!(results.iter().all(Result::is_err));
    });
}

#[test]
fn bootstrap_is_restricted_bounded_and_validates_plugin_ids() {
    run(async {
        let specs = PluginVm::parse_bootstrap("assert(os==nil and io==nil and require==nil and setmetatable==nil); return {plugins={{id='one',entry='one.lua'},{id='two',entry='two.lua'}}}").unwrap();
        assert_eq!(
            specs
                .iter()
                .map(|spec| spec.id.as_str())
                .collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert_eq!(specs[1].entry, PathBuf::from("two.lua"));
        for source in [
            "return {plugins={{id='same',entry='one.lua'},{id='same',entry='two.lua'}}}",
            "return {plugins={{id='',entry='one.lua'}}}",
            "return {plugins={{id='one',entry=''}}}",
            "return {plugins={{id='one'}}}",
            "return 1",
        ] {
            assert!(PluginVm::parse_bootstrap(source).is_err(), "{source}");
        }
        assert!(
            PluginVm::parse_bootstrap("while true do end")
                .unwrap_err()
                .contains("instruction limit")
        );
        assert!(
            PluginVm::parse_bootstrap("return {plugins=string.rep('x',32*1024*1024)}")
                .unwrap_err()
                .contains("memory")
        );
        assert!(
            PluginVm::parse_bootstrap("return {plugins={}}")
                .unwrap()
                .is_empty()
        );
    });
}

struct ScopeHost {
    entered: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl Host for ScopeHost {
    fn request(
        &self,
        _: String,
        request: HostRequest,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let entered = self.entered.clone();
        let release = self.release.clone();
        async move {
            match request {
                HostRequest::StorageGet { .. } => {
                    entered.send(()).await.unwrap();
                    release.recv().await.unwrap();
                    Ok(Value::Null)
                }
                HostRequest::OpenPanel { .. } => Ok(json!("opened")),
                _ => Ok(Value::Null),
            }
        }
        .boxed()
    }
}

#[test]
fn creation_and_reporting_guards_are_callback_local() {
    run(async {
        let root = TempDir::new().unwrap();
        std::fs::write(root.path().join("scope.lua"), r#"
            marcterm.hook('terminal.creating',function(ctx)
                marcterm.storage:get('wait')
                local ok, err=pcall(function() marcterm.open_panel{workspace_session_id='test-session',command={'no'}} end)
                assert(not ok and string.find(tostring(err),'forbidden'))
                ctx.finished=true
            end)
            marcterm.action{name='open',title='Open',run=function() return marcterm.open_panel{workspace_session_id='test-session',command={'yes'}} end}
            marcterm.on('open',function() assert(marcterm.open_panel{workspace_session_id='test-session',command={'event'}}=='opened') end)
            marcterm.on_message(function()
                return marcterm.open_panel{workspace_session_id='test-session',command={'no'}}
            end)
        "#).unwrap();
        let (entered, waiting) = async_channel::bounded(1);
        let (release, released) = async_channel::bounded(1);
        let vm = PluginVm::start(
            root.path().into(),
            vec![PluginSpec {
                id: "scope".into(),
                entry: "scope.lua".into(),
            }],
            Arc::new(ScopeHost {
                entered,
                release: released,
            }),
        )
        .await
        .unwrap();
        let hook = vm.hook("terminal.creating".into(), json!({"command":["original"]}));
        let concurrent = async {
            waiting.recv().await.unwrap();
            assert_eq!(
                vm.invoke("scope".into(), "open".into(), json!({}), json!({}))
                    .await
                    .unwrap(),
                json!("opened")
            );
            vm.event("open".into(), json!({})).await.unwrap();
            let error = vm
                .message("scope".into(), json!({}), json!({}))
                .await
                .unwrap_err();
            assert!(
                error.contains("cannot create terminals from reporting callback"),
                "{error}"
            );
            release.send(()).await.unwrap();
        };
        let (context, ()) = futures::join!(hook, concurrent);
        assert_eq!(
            context.unwrap(),
            json!({"command":["original"],"finished":true})
        );
        vm.shutdown().await;
    });
}

struct CancelNotice(async_channel::Sender<()>);

impl Drop for CancelNotice {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

struct CancelHost {
    entered: async_channel::Sender<()>,
    canceled: async_channel::Sender<()>,
}

impl Host for CancelHost {
    fn request(&self, _: String, _: HostRequest) -> BoxFuture<'static, Result<Value, String>> {
        let entered = self.entered.clone();
        let notice = CancelNotice(self.canceled.clone());
        async move {
            let _notice = notice;
            entered.send(()).await.unwrap();
            futures::future::pending().await
        }
        .boxed()
    }
}

#[test]
fn canceled_startup_and_dispatch_release_host_futures() {
    run(async {
        let root = TempDir::new().unwrap();
        std::fs::write(
            root.path().join("startup.lua"),
            "marcterm.storage:get('wait')",
        )
        .unwrap();
        let (entered, waiting) = async_channel::bounded(1);
        let (canceled, cancellation) = async_channel::bounded(1);
        let host = Arc::new(CancelHost { entered, canceled });
        let mut starting = Box::pin(PluginVm::start(
            root.path().into(),
            vec![PluginSpec {
                id: "startup".into(),
                entry: "startup.lua".into(),
            }],
            host.clone(),
        ));
        futures::select! {
            _ = waiting.recv().fuse() => {},
            _ = starting.as_mut().fuse() => panic!("startup should await its host"),
        }
        drop(starting);
        cancellation.recv().await.unwrap();

        std::fs::write(root.path().join("action.lua"), "marcterm.action{name='wait',title='Wait',run=function() return marcterm.storage:get('wait') end}").unwrap();
        let vm = PluginVm::start(
            root.path().into(),
            vec![PluginSpec {
                id: "action".into(),
                entry: "action.lua".into(),
            }],
            host,
        )
        .await
        .unwrap();
        let mut invoking =
            Box::pin(vm.invoke("action".into(), "wait".into(), json!({}), json!({})));
        futures::select! {
            _ = waiting.recv().fuse() => {},
            _ = invoking.as_mut().fuse() => panic!("action should await its host"),
        }
        drop(invoking);
        cancellation.recv().await.unwrap();
        assert_eq!(vm.actions().await.unwrap().len(), 1);
        vm.shutdown().await;
    });
}

#[test]
fn absent_context_fields_are_nil_and_event_failures_do_not_skip_other_callbacks() {
    run(async {
        let host = Arc::new(TestHost::default());
        let (_root, vm) = start(
            &[
                (
                    "broken",
                    "marcterm.on('ready', function() error('failed observer') end)",
                ),
                (
                    "working",
                    r#"
marcterm.hook('terminal.creating', function(ctx)
    assert(ctx.panel_key == nil)
    ctx.command = { '/bin/sh' }
end)
marcterm.on('ready', function() error('another failed observer') end)
marcterm.on('ready', function() marcterm.storage:set('observed', true) end)
marcterm.action { name = 'observed', title = 'Observed', run = function()
    return marcterm.storage:get('observed')
end }
"#,
                ),
            ],
            host,
        )
        .await;
        let creation = vm
            .hook(
                "terminal.creating".into(),
                json!({"panel_key": null, "command": null, "cwd": null}),
            )
            .await
            .unwrap();
        assert_eq!(creation["command"], json!(["/bin/sh"]));
        assert!(vm.observes("ready".into()).await.unwrap());
        assert!(!vm.observes("unknown".into()).await.unwrap());
        assert!(vm.event("ready".into(), json!({})).await.is_err());
        assert_eq!(
            vm.invoke("working".into(), "observed".into(), json!({}), json!({}))
                .await
                .unwrap(),
            true
        );
        vm.shutdown().await;
    });
}

#[test]
fn storage_rejects_ambiguous_or_non_json_values_before_calling_host() {
    run(async {
        let host = Arc::new(TestHost::default());
        let (_root, vm) = start(
            &[(
                "storage",
                r#"
marcterm.action { name = 'invalid', title = 'Invalid', run = function(_, args)
    local value
    if args.kind == 'cycle' then
        value = {}
        value.self = value
    elseif args.kind == 'mixed' then
        value = { [1] = 'one', named = true }
    elseif args.kind == 'sparse' then
        value = { [2] = true }
    elseif args.kind == 'function' then
        value = function() end
    elseif args.kind == 'infinite' then
        value = math.huge
    end
    marcterm.storage:set('invalid', value)
end }
"#,
            )],
            host.clone(),
        )
        .await;
        for kind in ["cycle", "mixed", "sparse", "function", "infinite"] {
            assert!(
                vm.invoke(
                    "storage".into(),
                    "invalid".into(),
                    json!({}),
                    json!({"kind":kind})
                )
                .await
                .is_err()
            );
        }
        assert!(host.requests.lock().unwrap().is_empty());
        vm.shutdown().await;
    });
}
