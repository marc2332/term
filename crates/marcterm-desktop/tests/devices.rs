use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use freya::prelude::*;
use freya_testing::prelude::*;
use futures::executor::block_on;
#[cfg(feature = "simulate-android")]
use marcterm_android::shell::{AndroidEnvironment, AndroidShell, KeyboardControl};
use marcterm_client::{Connection, StreamCommand, StreamEvent};
use marcterm_desktop::shell::DesktopShell;
use marcterm_protocol::{AgentProfileDraft, TabId, WorkspaceCommand, WorkspacePanel, WorkspaceTab};
use marcterm_secrets::{ExposeSecret, Secrets};
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;
use marcterm_ui::DeviceProfile;

struct Server {
    runtime: tokio::runtime::Runtime,
    state: ServerState,
    task: tokio::task::JoinHandle<()>,
    directory: tempfile::TempDir,
    id: String,
    endpoint: String,
    api_key: String,
    session_id: String,
}
impl Server {
    fn new() -> Self {
        Self::with_shell(None)
    }

    fn with_shell(shell: Option<String>) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let (_, api_key) = ApiKeys::new(directory.path().to_path_buf())
            .create("UI test")
            .unwrap();
        let id = random_id();
        let state = ServerState::new(Auth::new(directory.path().to_path_buf()), id.clone())
            .with_shell(shell);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (endpoint, task) = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let application = router(state.clone());
            (
                endpoint,
                tokio::spawn(async move {
                    axum::serve(listener, application).await.unwrap();
                }),
            )
        });
        let session_id = runtime.block_on(async {
            let connection = Connection::connect(&endpoint, &api_key, Some(&id))
                .await
                .unwrap();
            let session = connection
                .create_workspace_session("Test session")
                .await
                .unwrap();
            connection.logout().await.unwrap();
            session.id
        });
        Self {
            runtime,
            state,
            task,
            directory,
            id,
            endpoint,
            api_key,
            session_id,
        }
    }
    fn profile(&self, name: &str) -> DeviceProfile {
        DeviceProfile {
            id: self.id.clone(),
            name: name.into(),
            endpoint: self.endpoint.clone(),
        }
    }
    fn sessions(&self) -> Vec<marcterm_server::sessions::SessionInfo> {
        self.runtime.block_on(async {
            self.state
                .sessions
                .lock()
                .await
                .values()
                .map(|session| session.info().unwrap())
                .collect()
        })
    }
    fn has_output(&self, text: &str) -> bool {
        self.runtime.block_on(async {
            self.state.sessions.lock().await.values().any(|session| {
                session.subscribe(1).is_ok_and(|(events, _)| {
                    let data: Vec<u8> = events
                        .into_iter()
                        .flat_map(|event| match event {
                            marcterm_server::sessions::TerminalEvent::Output { data, .. }
                            | marcterm_server::sessions::TerminalEvent::Snapshot { data, .. } => {
                                data
                            }
                            _ => Vec::new(),
                        })
                        .collect();
                    String::from_utf8_lossy(&data).contains(text)
                })
            })
        })
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.runtime.block_on(self.state.shutdown());
        self.task.abort();
    }
}

fn label_exists(runner: &TestingRunner, text: &str) -> bool {
    runner
        .find(|_, element| {
            Label::try_downcast(element)
                .filter(|label| label.text == text)
                .map(|_| ())
        })
        .is_some()
}
#[track_caller]
fn click_label(runner: &mut TestingRunner, text: &str) {
    wait_for(runner, |runner| label_exists(runner, text));
    let point = runner
        .find(|node, element| {
            Label::try_downcast(element)
                .filter(|label| label.text == text)
                .map(|_| node.layout().area.center().to_f64())
        })
        .unwrap_or_else(|| panic!("Missing label: {text}"));
    runner.click_at(point);
    runner.sync_and_update();
}
fn click_action(runner: &mut TestingRunner, label: &str) {
    let point = runner
        .find(|node, element| {
            (element.accessibility().builder.label() == Some(label))
                .then(|| node.layout().area.center().to_f64())
        })
        .unwrap_or_else(|| panic!("Missing action: {label}"));
    runner.click_at(point);
    runner.sync_and_update();
}

fn device_status_exists(runner: &TestingRunner, status: &str) -> bool {
    runner
        .find(|_, element| (element.accessibility().builder.label() == Some(status)).then_some(()))
        .is_some()
}

fn right_click_label(runner: &mut TestingRunner, text: &str) {
    let point = runner
        .find(|node, element| {
            Label::try_downcast(element)
                .filter(|label| label.text == text)
                .map(|_| node.layout().area.center().to_f64())
        })
        .unwrap_or_else(|| panic!("Missing label: {text}"));
    runner.move_cursor_to(point);
    for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
        runner.send_event(PlatformEvent::Mouse {
            name,
            cursor: point,
            button: Some(MouseButton::Right),
        });
        runner.sync_and_update();
    }
}

fn remove_device(runner: &mut TestingRunner, device: &str) {
    right_click_label(runner, device);
    click_label(runner, "Remove");
}

fn manage_sessions(runner: &mut TestingRunner) {
    runner.poll_n(Duration::from_millis(10), 20);
    let picker = |runner: &TestingRunner| {
        runner.find(|node, element| {
            (element.accessibility().builder.role() == AccessibilityRole::ListBox)
                .then(|| node.layout().area.center().to_f64())
        })
    };
    runner.click_at(picker(runner).expect("Server picker is missing"));
    wait_for(runner, |runner| label_exists(runner, "Manage sessions"));
    click_label(runner, "Manage sessions");
    wait_for(runner, |runner| label_exists(runner, "Sessions"));
}

fn paragraph_exists(runner: &TestingRunner, text: &str) -> bool {
    runner
        .find(|_, element| {
            Paragraph::try_downcast(element)
                .filter(|paragraph| {
                    paragraph
                        .spans
                        .iter()
                        .map(|span| span.text.as_ref())
                        .collect::<String>()
                        == text
                })
                .map(|_| ())
        })
        .is_some()
}

fn click_paragraph(runner: &mut TestingRunner, text: &str) {
    let point = runner
        .find(|node, element| {
            Paragraph::try_downcast(element)
                .filter(|paragraph| {
                    paragraph
                        .spans
                        .iter()
                        .map(|span| span.text.as_ref())
                        .collect::<String>()
                        == text
                })
                .map(|_| node.layout().area.center().to_f64())
        })
        .unwrap_or_else(|| panic!("Missing paragraph: {text}"));
    runner.click_at(point);
    runner.sync_and_update();
}

fn click_last_label(runner: &mut TestingRunner, text: &str) {
    let points = runner.find_many(|node, element| {
        Label::try_downcast(element)
            .filter(|label| label.text == text)
            .map(|_| node.layout().area.center().to_f64())
    });
    runner.click_at(
        *points
            .last()
            .unwrap_or_else(|| panic!("Missing label: {text}")),
    );
    runner.sync_and_update();
}
fn fill_input(runner: &mut TestingRunner, placeholder: &str, text: &str) {
    let point = runner
        .find(|node, element| {
            Paragraph::try_downcast(element)
                .filter(|paragraph| paragraph.spans.iter().any(|span| span.text == placeholder))
                .map(|_| node.layout().area.center().to_f64())
        })
        .unwrap_or_else(|| panic!("Missing input: {placeholder}"));
    runner.click_at(point);
    runner.write_text(text);
    runner.sync_and_update();
}
#[track_caller]
fn wait_for(runner: &mut TestingRunner, predicate: impl Fn(&TestingRunner) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        runner.sync_and_update();
        if predicate(runner) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for UI: {:?}",
            runner.find_many(
                |_, element| Label::try_downcast(element).map(|label| label.text.clone())
            )
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn launch(path: PathBuf, width: f32) -> TestingRunner {
    launch_with_secrets(
        path,
        width,
        Secrets::with_store(keyring_core::mock::Store::new().unwrap()),
    )
}

fn launch_with_secrets(path: PathBuf, width: f32, secrets: Secrets) -> TestingRunner {
    let mut runner = TestingRunner::new(
        move || DesktopShell {
            profile_path: path.clone(),
        },
        (width, 900.).into(),
        move |runner| {
            runner.provide_root_context(move || secrets);
        },
        1.,
    )
    .0;
    wait_for(&mut runner, |runner| {
        !label_exists(runner, "Loading saved devices…")
    });
    runner
}
#[cfg(feature = "simulate-android")]
#[derive(Clone, Copy)]
struct KeyboardEvents {
    height: State<f32>,
    requests: State<usize>,
}

#[cfg(feature = "simulate-android")]
impl KeyboardEvents {
    fn get() -> Self {
        consume_context()
    }
}

#[cfg(feature = "simulate-android")]
fn launch_android(path: PathBuf) -> (TestingRunner, State<f32>, State<usize>) {
    launch_android_with_secrets(
        path,
        Secrets::with_store(keyring_core::mock::Store::new().unwrap()),
    )
}

#[cfg(feature = "simulate-android")]
fn launch_android_with_secrets(
    path: PathBuf,
    secrets: Secrets,
) -> (TestingRunner, State<f32>, State<usize>) {
    let (mut runner, events) = TestingRunner::new(
        move || {
            let keyboard = use_hook(KeyboardEvents::get);
            AndroidShell {
                profile_path: path.clone(),
                environment: AndroidEnvironment {
                    keyboard_height: keyboard.height.into_readable(),
                    ..AndroidEnvironment::default()
                },
            }
        },
        (390., 900.).into(),
        move |runner| {
            runner.provide_root_context(|| secrets);
            let events = runner.provide_root_context(|| KeyboardEvents {
                height: State::create(0.),
                requests: State::create(0),
            });
            let mut requests = events.requests;
            runner.provide_root_context(move || {
                KeyboardControl((move |()| *requests.write() += 1).into())
            });
            events
        },
        1.,
    );
    wait_for(&mut runner, |runner| label_exists(runner, "Your devices"));
    (runner, events.height, events.requests)
}

fn terminal_count(runner: &TestingRunner) -> usize {
    runner
        .find_many(|_, element| {
            (element as &dyn std::any::Any)
                .is::<freya::terminal::Terminal>()
                .then_some(())
        })
        .len()
}
fn shortcut(runner: &mut TestingRunner, key: &str, modifiers: Modifiers) {
    runner.send_event(PlatformEvent::Keyboard {
        name: KeyboardEventName::KeyDown,
        key: Key::Character(key.into()),
        code: Code::Unidentified,
        modifiers,
    });
    runner.sync_and_update();
}
fn sign_in(runner: &mut TestingRunner, api_key: &str) {
    wait_for(runner, |runner| {
        paragraph_exists(runner, "16-character API key")
    });
    fill_input(runner, "16-character API key", api_key);
    click_label(runner, "Connect");
    wait_for(runner, |runner| label_exists(runner, "Test session"));
    runner.poll_n(Duration::from_millis(10), 20);
    click_label(runner, "Test session");
    wait_for(runner, |runner| !label_exists(runner, "Sessions"));
    runner.poll_n(Duration::from_millis(10), 20);
}

#[test]
fn local_server_button_connects_without_requesting_an_api_key() {
    use marcterm_desktop::shell::LocalServerLauncher;
    use std::sync::Arc;

    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("local-devices.json");
    let profile_path = path.clone();
    let mut profile = server.profile("Local server");
    profile.id.push_str(":local");
    let api_key = server.api_key.clone();
    let mut runner = TestingRunner::new(
        move || DesktopShell {
            profile_path: profile_path.clone(),
        },
        (1100., 900.).into(),
        move |runner| {
            runner.provide_root_context(|| {
                Secrets::with_store(keyring_core::mock::Store::new().unwrap())
            });
            runner.provide_root_context(move || {
                LocalServerLauncher(Arc::new(move || {
                    Ok((profile.clone(), api_key.clone().into()))
                }))
            });
        },
        1.,
    )
    .0;
    runner.sync_and_update();
    click_label(&mut runner, "Run local server");
    wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
    assert!(!paragraph_exists(&runner, "16-character API key"));
    wait_for(&mut runner, |_| {
        block_on(DeviceProfile::load(&path)).is_ok_and(|profiles| profiles.len() == 1)
    });
    assert!(
        !std::fs::read_to_string(path)
            .unwrap()
            .contains(&server.api_key)
    );
    click_last_label(&mut runner, "Local server");
    wait_for(&mut runner, |runner| label_exists(runner, "Manage devices"));
    click_label(&mut runner, "Manage devices");
    wait_for(&mut runner, |runner| label_exists(runner, "Your devices"));
    assert!(!label_exists(&runner, "Run local server"));
    click_action(&mut runner, "Disconnect Local server");
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Disconnected")
    });
    assert!(!device_status_exists(&runner, "Disconnect Local server"));
    assert!(!label_exists(&runner, "Disconnected"));
    click_label(&mut runner, "Local server");
    wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
    assert!(!paragraph_exists(&runner, "16-character API key"));
}

#[test]
fn local_server_start_failure_is_shown_and_can_be_retried() {
    use marcterm_desktop::shell::LocalServerLauncher;
    use std::sync::Arc;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.json");
    let mut runner = TestingRunner::new(
        move || DesktopShell {
            profile_path: path.clone(),
        },
        (1100., 900.).into(),
        |runner| {
            runner.provide_root_context(|| {
                Secrets::with_store(keyring_core::mock::Store::new().unwrap())
            });
            runner.provide_root_context(|| {
                LocalServerLauncher(Arc::new(|| Err("Launch failed".into())))
            });
        },
        1.,
    )
    .0;
    runner.sync_and_update();
    for _ in 0..2 {
        click_label(&mut runner, "Run local server");
        wait_for(&mut runner, |runner| {
            label_exists(runner, "Could not run local server: Launch failed")
        });
        assert!(label_exists(&runner, "Run local server"));
    }
}

#[test]
fn api_key_paste_secure_storage_and_restart_reconnection_work() {
    use freya::clipboard::{ClipboardProvider, MemoryClipboard, TransferData};

    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("remembered.json");
    let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
    let provided_secrets = secrets.clone();
    let provided_key = server.api_key.clone();
    let profile_path = path.clone();
    let mut runner = TestingRunner::new(
        move || DesktopShell {
            profile_path: profile_path.clone(),
        },
        (1100., 900.).into(),
        move |runner| {
            runner.provide_root_context(move || provided_secrets);
            let clipboard = MemoryClipboard::default();
            block_on(clipboard.set(TransferData::text(provided_key))).unwrap();
            GlobalContexts::get().insert_context(Clipboard::create(Box::new(clipboard)));
        },
        1.,
    )
    .0;
    runner.sync_and_update();
    click_label(&mut runner, "Add a device");
    fill_input(&mut runner, "Build server", "Remembered server");
    fill_input(&mut runner, "http://127.0.0.1:8787", &server.endpoint);
    click_action(&mut runner, "Paste from clipboard");
    runner.sync_and_update();
    click_label(&mut runner, "Connect");
    wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
    wait_for(&mut runner, |_| secrets.load(&server.id).unwrap().is_some());
    wait_for(&mut runner, |_| {
        block_on(DeviceProfile::load(&path))
            .is_ok_and(|profiles| profiles == vec![server.profile("Remembered server")])
    });
    assert_eq!(
        secrets.load(&server.id).unwrap().unwrap().expose_secret(),
        server.api_key
    );
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains(&server.api_key)
    );
    drop(runner);

    let mut runner = launch_with_secrets(path.clone(), 1100., secrets.clone());
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Connected")
    });
    click_action(&mut runner, "Disconnect Remembered server");
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Disconnected")
    });
    assert!(secrets.load(&server.id).unwrap().is_some());
    click_label(&mut runner, "Remembered server");
    wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
    assert!(!paragraph_exists(&runner, "16-character API key"));
    drop(runner);

    let mut runner = launch_with_secrets(path, 1100., secrets.clone());
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Connected")
    });
    remove_device(&mut runner, "Remembered server");
    wait_for(&mut runner, |_| secrets.load(&server.id).unwrap().is_none());
    assert!(label_exists(&runner, "No saved devices yet."));
}

struct DelayedCredentialStore {
    inner: std::sync::Arc<keyring_core::CredentialStore>,
    delay: std::sync::atomic::AtomicBool,
}

impl keyring_core::api::CredentialStoreApi for DelayedCredentialStore {
    fn vendor(&self) -> String {
        self.inner.vendor()
    }

    fn id(&self) -> String {
        self.inner.id()
    }

    fn build(
        &self,
        service: &str,
        user: &str,
        modifiers: Option<&std::collections::HashMap<&str, &str>>,
    ) -> keyring_core::Result<keyring_core::Entry> {
        if self.delay.swap(false, std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(6));
        }
        self.inner.build(service, user, modifiers)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[test]
fn stalled_saved_credentials_time_out_and_allow_reconnecting() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("delayed-keyring.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Delayed keyring")],
    ))
    .unwrap();
    let store = keyring_core::mock::Store::new().unwrap();
    Secrets::with_store(store.clone())
        .save(&server.id, &server.api_key)
        .unwrap();
    let secrets = Secrets::with_store(std::sync::Arc::new(DelayedCredentialStore {
        inner: store,
        delay: std::sync::atomic::AtomicBool::new(true),
    }));
    let mut runner = launch_with_secrets(path, 1100., secrets);
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Reading saved API key…")
    });
    wait_for(&mut runner, |runner| {
        device_status_exists(
            runner,
            "Saved API key timed out. Unlock your keyring or enter the key again.",
        )
    });
    assert_eq!(
        server
            .runtime
            .block_on(server.state.auth.connected_clients()),
        0
    );
    click_label(&mut runner, "Delayed keyring");
    wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
    assert!(!paragraph_exists(&runner, "16-character API key"));
    runner.poll_n(Duration::from_millis(20), 60);
    assert!(label_exists(&runner, "Sessions"));
    assert_eq!(
        server
            .runtime
            .block_on(server.state.auth.connected_clients()),
        1
    );
}

#[test]
fn server_aliases_have_unique_names_and_independent_saved_credentials() {
    let first = Server::new();
    let _runtime_guard = first.runtime.enter();
    let second = Server::new();
    let path = first.directory.path().join("duplicate-device.json");
    let original = first.profile("Original server");
    block_on(DeviceProfile::save(&path, std::slice::from_ref(&original))).unwrap();
    let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
    secrets.save(&first.id, &first.api_key).unwrap();
    let (_, duplicate_key) = ApiKeys::new(first.directory.path().to_path_buf())
        .create("Duplicate connection")
        .unwrap();
    let mut runner = launch_with_secrets(path.clone(), 1100., secrets.clone());
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Connected")
    });
    click_label(&mut runner, "Add a device");
    fill_input(&mut runner, "Build server", "Original server");
    fill_input(&mut runner, "http://127.0.0.1:8787", &second.endpoint);
    fill_input(&mut runner, "16-character API key", &second.api_key);
    click_label(&mut runner, "Connect");
    wait_for(&mut runner, |runner| {
        label_exists(
            runner,
            "A device with this name is already saved. Choose a different name.",
        )
    });
    assert_eq!(
        block_on(DeviceProfile::load(&path)).unwrap(),
        vec![original.clone()]
    );
    assert_eq!(
        secrets.load(&first.id).unwrap().unwrap().expose_secret(),
        first.api_key
    );
    assert!(label_exists(&runner, "Original server"));
    assert!(!label_exists(&runner, "Second server"));
    click_label(&mut runner, "Cancel");
    runner.poll_n(Duration::from_millis(10), 25);
    wait_for(&mut runner, |_| {
        first.runtime.block_on(first.state.auth.connected_clients()) == 1
    });

    click_label(&mut runner, "Add a device");
    fill_input(&mut runner, "Build server", "Alternative access");
    fill_input(&mut runner, "http://127.0.0.1:8787", &first.endpoint);
    sign_in(&mut runner, &duplicate_key);
    let alias_id = format!("{}:Alternative access", first.id);
    wait_for(&mut runner, |_| {
        secrets.load(&alias_id).unwrap().is_some()
            && block_on(DeviceProfile::load(&path)).is_ok_and(|profiles| profiles.len() == 2)
    });
    let profiles = block_on(DeviceProfile::load(&path)).unwrap();
    assert_eq!(profiles.len(), 2);
    assert!(profiles.contains(&original));
    let alias = profiles
        .iter()
        .find(|profile| profile.id == alias_id)
        .unwrap();
    assert_eq!(alias.name, "Alternative access");
    assert_eq!(alias.endpoint, original.endpoint);
    assert_eq!(
        secrets.load(&alias_id).unwrap().unwrap().expose_secret(),
        duplicate_key
    );
    assert_eq!(
        secrets.load(&first.id).unwrap().unwrap().expose_secret(),
        first.api_key
    );
    drop(runner);
    let connected_clients = first.runtime.block_on(first.state.auth.connected_clients());
    let mut runner = launch_with_secrets(path, 1100., secrets);
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Connected")
            && first.runtime.block_on(first.state.auth.connected_clients()) == connected_clients + 2
    });
    assert!(label_exists(&runner, "Original server"));
    assert!(label_exists(&runner, "Alternative access"));
}

#[test]
fn revoked_saved_api_key_requires_a_new_key() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("revoked.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Revoked server")],
    ))
    .unwrap();
    let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
    secrets.save(&server.id, &server.api_key).unwrap();
    ApiKeys::new(server.directory.path().to_path_buf())
        .remove("UI test")
        .unwrap();
    let mut runner = launch_with_secrets(path, 1100., secrets);
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Invalid credentials or authentication unavailable")
    });
    click_label(&mut runner, "Revoked server");
    wait_for(&mut runner, |runner| {
        paragraph_exists(runner, "16-character API key")
    });
    assert!(!label_exists(&runner, "Open Project"));
}

#[test]
fn scrolling_device_cards_reaches_the_add_device_action() {
    fn contains_label(node: &freya_testing::TestingNode, text: &str) -> bool {
        Label::try_downcast(node.element().as_ref()).is_some_and(|label| label.text == text)
            || node
                .children()
                .iter()
                .any(|child| contains_label(child, text))
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.json");
    let names = ["First device", "Second device", "Third device"];
    let profiles = names.map(|name| DeviceProfile {
        id: name.to_owned(),
        name: name.to_owned(),
        endpoint: "http://127.0.0.1:8787".into(),
    });
    block_on(DeviceProfile::save(&path, &profiles)).unwrap();

    let card_center = |runner: &TestingRunner, name: &str| {
        runner
            .find(|node, element| {
                (element.accessibility().builder.role() == AccessibilityRole::Button
                    && contains_label(&node, name))
                .then(|| node.layout().area.center())
            })
            .unwrap_or_else(|| panic!("Missing card: {name}"))
    };

    let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
    let window_width = 390.;
    let mut narrow = launch_with_secrets(path, window_width, secrets);
    let start = card_center(&narrow, names[0]).to_f64();
    narrow.scroll_at(start, (-800., 0.));
    wait_for(&mut narrow, |runner| {
        card_center(runner, "Add a device").x < window_width
    });
    click_label(&mut narrow, "Add a device");
    assert!(label_exists(&narrow, "Add device"));
}

#[test]
fn cancelled_device_dialog_discards_edits_and_errors() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.json");
    let mut runner = launch(path, 1100.);

    click_label(&mut runner, "Add a device");
    fill_input(&mut runner, "Build server", "Discarded device");
    fill_input(
        &mut runner,
        "http://127.0.0.1:8787",
        "http://unused.example:8787",
    );
    runner.press_key(Key::Named(NamedKey::Enter));
    runner.sync_and_update();
    assert!(label_exists(&runner, "Enter the API key"));
    click_label(&mut runner, "Cancel");
    runner.poll_n(Duration::from_millis(10), 20);

    click_label(&mut runner, "Add a device");
    assert!(paragraph_exists(&runner, "Build server"));
    assert!(paragraph_exists(&runner, "http://127.0.0.1:8787"));
    assert!(paragraph_exists(&runner, "16-character API key"));
    assert!(!label_exists(&runner, "Enter the API key"));
    click_label(&mut runner, "Cancel");
    assert!(label_exists(&runner, "No saved devices yet."));
}

#[test]
fn reopening_a_session_reuses_its_existing_terminal() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let connection = server
        .runtime
        .block_on(Connection::connect(
            &server.endpoint,
            &server.api_key,
            Some(&server.id),
        ))
        .unwrap()
        .for_workspace_session(&server.session_id)
        .unwrap();
    let current = server
        .runtime
        .block_on(connection.create_session(None))
        .unwrap();
    let tab_id = TabId::new();
    let tab = serde_json::json!({
        "id": tab_id,
        "custom_title": "Restored terminal",
        "worktree": null,
        "group": null,
        "layout": {"Leaf": {"cwd": current.cwd, "session_id": current.id}},
        "active_leaf": 0,
    });
    let revision = server
        .runtime
        .block_on(connection.workspace_layout())
        .unwrap()
        .revision;
    server.runtime.block_on(connection.save_workspace_layout(revision, serde_json::json!({
        "started_at": 0, "saved_at": 0, "projects": [], "loose_tabs": [tab.clone()], "active_tab": 0,
    }))).unwrap().unwrap();
    let path = server.directory.path().join("restored-tabs.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Restored server")],
    ))
    .unwrap();
    let mut runner = TestingRunner::new(
        move || DesktopShell {
            profile_path: path.clone(),
        },
        (1100., 900.).into(),
        |runner| {
            runner.provide_root_context(|| {
                Secrets::with_store(keyring_core::mock::Store::new().unwrap())
            });
        },
        1.,
    )
    .0;
    click_label(&mut runner, "Restored server");
    sign_in(&mut runner, &server.api_key);
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Restored terminal")
    });
    wait_for(&mut runner, |_| server.sessions()[0].controller_attached);
    assert!(!label_exists(&runner, "Sessions"));
    manage_sessions(&mut runner);
    wait_for(&mut runner, |runner| label_exists(runner, "Test session"));
    click_label(&mut runner, "Test session");
    wait_for(&mut runner, |runner| terminal_count(runner) == 1);
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Restored terminal")
    });
    wait_for(&mut runner, |_| server.sessions()[0].controller_attached);
    assert_eq!(server.sessions().len(), 1);
    assert_eq!(server.sessions()[0].id, current.id);
    assert_eq!(terminal_count(&runner), 1);
}

#[test]
fn home_creates_renames_and_reopens_sessions() {
    {
        let server = Server::new();
        let _runtime_guard = server.runtime.enter();
        let connection = server
            .runtime
            .block_on(Connection::connect(
                &server.endpoint,
                &server.api_key,
                Some(&server.id),
            ))
            .unwrap();
        let mut workspaces = Vec::new();
        let mut session_ids = Vec::new();
        for name in ["Work", "Personal"] {
            let session = server
                .runtime
                .block_on(connection.create_workspace_session(name))
                .unwrap();
            let scoped = connection.for_workspace_session(&session.id).unwrap();
            let terminal = server
                .runtime
                .block_on(scoped.create_session(None))
                .unwrap();
            let revision = server
                .runtime
                .block_on(scoped.workspace_layout())
                .unwrap()
                .revision;
            server.runtime.block_on(scoped.save_workspace_layout(revision, serde_json::json!({
                "started_at": 0, "saved_at": 0, "projects": [], "active_tab": 0,
                "loose_tabs": [{"id": TabId::new(), "custom_title": format!("{name} terminal"),
                    "layout": {"Leaf": {"session_id": terminal.id, "cwd": terminal.cwd}}, "active_leaf": 0}]
            }))).unwrap().unwrap();
            session_ids.push(session.id);
            workspaces.push((scoped, terminal.id));
        }
        let path = server.directory.path().join("chooser.json");
        block_on(DeviceProfile::save(
            &path,
            &[server.profile("Choice server")],
        ))
        .unwrap();
        let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
        let mut runner = launch_with_secrets(path, 1100., secrets);
        click_label(&mut runner, "Choice server");
        wait_for(&mut runner, |runner| {
            paragraph_exists(runner, "16-character API key")
        });
        fill_input(&mut runner, "16-character API key", &server.api_key);
        click_label(&mut runner, "Connect");
        wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
        assert!(label_exists(&runner, "just now"));
        assert!(label_exists(&runner, "New workspace"));
        assert!(label_exists(&runner, "Work"));
        assert!(label_exists(&runner, "Personal"));
        assert!(!label_exists(&runner, "Recent sessions"));
        assert!(!label_exists(&runner, "Recent projects"));
        assert!(!paragraph_exists(&runner, "Session name"));
        assert_eq!(terminal_count(&runner), 0);
        for (scoped, terminal) in &workspaces {
            assert!(
                !server
                    .runtime
                    .block_on(scoped.session(terminal))
                    .unwrap()
                    .controller_attached
            );
        }

        runner.poll_n(Duration::from_millis(10), 20);
        let action = format!("Open session {}", session_ids[0]);
        click_action(&mut runner, &action);
        wait_for(&mut runner, |runner| terminal_count(runner) == 1);
        assert!(!label_exists(&runner, "Personal terminal"));
        let (work, terminal) = &workspaces[0];
        wait_for(&mut runner, |_| {
            server
                .runtime
                .block_on(work.session(terminal))
                .unwrap()
                .controller_attached
        });
        click_last_label(&mut runner, "Choice server");
        wait_for(&mut runner, |runner| {
            label_exists(runner, "Manage sessions")
        });
        click_label(&mut runner, "Manage sessions");
        wait_for(&mut runner, |runner| {
            label_exists(runner, "Sessions") && terminal_count(runner) == 0
        });
        wait_for(&mut runner, |_| {
            !server
                .runtime
                .block_on(work.session(terminal))
                .unwrap()
                .controller_attached
        });
        assert!(
            !server
                .runtime
                .block_on(work.session(terminal))
                .unwrap()
                .exited
        );

        click_action(&mut runner, &format!("Open session {}", session_ids[1]));
        wait_for(&mut runner, |runner| terminal_count(runner) == 1);
        let (personal, terminal) = &workspaces[1];
        wait_for(&mut runner, |_| {
            server
                .runtime
                .block_on(personal.session(terminal))
                .unwrap()
                .controller_attached
        });
        assert!(!label_exists(&runner, "Work terminal"));
        manage_sessions(&mut runner);
        wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
        click_action(&mut runner, &format!("Open session {}", session_ids[0]));
        wait_for(&mut runner, |runner| terminal_count(runner) == 1);
        assert_eq!(server.runtime.block_on(work.sessions()).unwrap().len(), 1);

        manage_sessions(&mut runner);
        wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
        let previous = server
            .runtime
            .block_on(connection.workspace_sessions())
            .unwrap();
        click_label(&mut runner, "New workspace");
        wait_for(&mut runner, |runner| terminal_count(runner) == 1);
        let sessions = server
            .runtime
            .block_on(connection.workspace_sessions())
            .unwrap();
        assert_eq!(sessions.len(), previous.len() + 1);
        let created = sessions
            .iter()
            .find(|session| !previous.iter().any(|previous| previous.id == session.id))
            .unwrap();
        assert_eq!(created.name, "Unnamed session");
        let scoped = connection.for_workspace_session(&created.id).unwrap();
        wait_for(&mut runner, |_| {
            server.runtime.block_on(scoped.sessions()).unwrap().len() == 1
                && server
                    .runtime
                    .block_on(scoped.workspace_layout())
                    .unwrap()
                    .snapshot
                    .is_some()
        });

        manage_sessions(&mut runner);
        let action = format!("Open session {}", created.id);
        wait_for(&mut runner, |runner| {
            runner
                .find(|_, element| {
                    (element.accessibility().builder.label() == Some(action.as_str())).then_some(())
                })
                .is_some()
        });
        runner.poll_n(Duration::from_millis(10), 20);
        right_click_label(&mut runner, "Unnamed session");
        click_label(&mut runner, "Rename");
        shortcut(
            &mut runner,
            "a",
            if cfg!(target_os = "macos") {
                Modifiers::META
            } else {
                Modifiers::CONTROL
            },
        );
        runner.write_text("Release notes");
        runner.press_key(Key::Named(NamedKey::Enter));
        wait_for(&mut runner, |runner| label_exists(runner, "Release notes"));
        assert_eq!(terminal_count(&runner), 0);
        click_action(&mut runner, &action);
        wait_for(&mut runner, |runner| terminal_count(runner) == 1);
        assert_eq!(
            server
                .runtime
                .block_on(connection.workspace_sessions())
                .unwrap()
                .len(),
            sessions.len()
        );

        manage_sessions(&mut runner);
        wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
        click_label(&mut runner, "New workspace");
        wait_for(&mut runner, |runner| terminal_count(runner) == 1);
        assert_eq!(
            server
                .runtime
                .block_on(connection.workspace_sessions())
                .unwrap()
                .len(),
            previous.len() + 2
        );
        assert_eq!(server.runtime.block_on(scoped.sessions()).unwrap().len(), 1);

        manage_sessions(&mut runner);
        right_click_label(&mut runner, "Release notes");
        click_label(&mut runner, "Remove");
        click_label(&mut runner, "Cancel");
        assert!(label_exists(&runner, "Release notes"));
        right_click_label(&mut runner, "Release notes");
        click_label(&mut runner, "Remove");
        wait_for(&mut runner, |runner| label_exists(runner, "Cancel"));
        click_label(&mut runner, "Remove");
        wait_for(&mut runner, |runner| !label_exists(runner, "Release notes"));
        assert!(label_exists(&runner, "Unnamed session"));
        assert!(label_exists(&runner, "Personal"));
        assert_eq!(
            server
                .runtime
                .block_on(scoped.sessions())
                .unwrap_err()
                .status
                .map(|status| status.as_u16()),
            Some(404)
        );
    }
}

#[test]
fn server_home_lists_a_project_workspace_as_a_session() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let project = server.directory.path().join("home-project");
    let trunk = project.join("trunk");
    std::fs::create_dir_all(&trunk).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .arg(&trunk)
            .status()
            .unwrap()
            .success()
    );
    let path = server.directory.path().join("styled-home.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Style server")],
    ))
    .unwrap();
    let mut runner = launch(path, 1100.);
    click_label(&mut runner, "Style server");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "Open Project");
    wait_for(&mut runner, |runner| {
        paragraph_exists(runner, "~/Projects/myproject")
    });
    fill_input(
        &mut runner,
        "~/Projects/myproject",
        &project.display().to_string(),
    );
    click_label(&mut runner, "Add");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && server.sessions().len() == 1
    });
    let connection = server
        .runtime
        .block_on(Connection::connect(
            &server.endpoint,
            &server.api_key,
            Some(&server.id),
        ))
        .unwrap();
    wait_for(&mut runner, |_| {
        server
            .runtime
            .block_on(connection.workspace_sessions())
            .unwrap()
            .iter()
            .any(|session| session.id == server.session_id && session.projects.contains(&project))
    });
    let project_session = server
        .runtime
        .block_on(connection.workspace_sessions())
        .unwrap()
        .into_iter()
        .find(|session| session.projects.contains(&project))
        .unwrap();
    let first_terminal = server.sessions()[0].id.clone();
    assert!(!label_exists(&runner, "Back to sessions"));
    runner.poll_n(Duration::from_millis(10), 20);
    click_last_label(&mut runner, "Style server");
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Manage sessions")
    });
    click_label(&mut runner, "Manage sessions");
    wait_for(&mut runner, |runner| label_exists(runner, "Sessions"));
    assert!(label_exists(&runner, "Test session"));
    assert!(!label_exists(&runner, "Recent projects"));
    assert!(!server.sessions()[0].exited);
    assert_eq!(terminal_count(&runner), 0);

    click_action(&mut runner, &format!("Open session {}", project_session.id));
    wait_for(&mut runner, |runner| terminal_count(runner) == 1);
    let terminals = server.sessions();
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].id, first_terminal);
    assert!(!terminals[0].exited);
}

#[test]
fn rapid_device_removals_persist_the_latest_profile_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.json");
    let profiles = ["Alpha", "Beta", "Gamma"].map(|name| DeviceProfile {
        id: name.to_lowercase(),
        name: name.into(),
        endpoint: "http://localhost:8090".into(),
    });
    block_on(DeviceProfile::save(&path, &profiles)).unwrap();
    let mut runner = launch(path.clone(), 1100.);

    remove_device(&mut runner, "Alpha");
    remove_device(&mut runner, "Beta");
    remove_device(&mut runner, "Gamma");
    wait_for(&mut runner, |_| {
        block_on(DeviceProfile::load(&path)).is_ok_and(|profiles| profiles.is_empty())
    });
    runner.poll_n(Duration::from_millis(10), 10);
    assert!(block_on(DeviceProfile::load(&path)).unwrap().is_empty());
    assert!(label_exists(&runner, "No saved devices yet."));
}

#[test]
fn invalid_saved_profiles_finish_loading_and_report_the_error() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.json");
    std::fs::write(&path, b"not json").unwrap();
    let runner = launch(path, 1100.);

    assert!(label_exists(&runner, "Add a device"));
    assert!(
        runner
            .find(|_, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text.starts_with("Cannot read saved devices:"))
                    .map(|_| ())
            })
            .is_some()
    );
}

#[test]
fn forgetting_a_device_preserves_other_device_buttons() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("devices.json");
    let profiles = [
        DeviceProfile {
            id: "alpha".into(),
            name: "Device Alpha".into(),
            endpoint: "http://alpha.example:8787".into(),
        },
        DeviceProfile {
            id: "beta".into(),
            name: "Device Beta".into(),
            endpoint: "http://beta.example:8787".into(),
        },
    ];
    block_on(DeviceProfile::save(&path, &profiles)).unwrap();
    let mut runner = launch(path.clone(), 1100.);
    let button_id = |runner: &TestingRunner| {
        let point = runner
            .find(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == "Device Beta")
                    .map(|_| node.layout().area.center())
            })
            .unwrap();
        runner
            .find(|node, element| {
                (element.accessibility().builder.role() == AccessibilityRole::Button
                    && node.layout().area.contains(point))
                .then_some(element.accessibility().a11y_id)
                .flatten()
            })
            .unwrap()
    };
    let original_id = button_id(&runner);

    assert!(!label_exists(&runner, "Remove"));
    remove_device(&mut runner, "Device Alpha");
    assert!(!label_exists(&runner, "Device Alpha"));
    assert_eq!(button_id(&runner), original_id);
    wait_for(&mut runner, |_| {
        block_on(DeviceProfile::load(&path)).is_ok_and(|saved| saved == profiles[1..])
    });

    click_label(&mut runner, "Device Beta");
    wait_for(&mut runner, |runner| {
        paragraph_exists(runner, "Device Beta")
    });
    assert!(paragraph_exists(&runner, "http://beta.example:8787"));
    click_label(&mut runner, "Cancel");
    runner.poll_n(Duration::from_millis(10), 20);

    remove_device(&mut runner, "Device Beta");
    assert!(label_exists(&runner, "No saved devices yet."));
    wait_for(&mut runner, |_| {
        block_on(DeviceProfile::load(&path)).is_ok_and(|saved| saved.is_empty())
    });
}

#[test]
fn original_sidebar_projects_worktrees_tabs_and_splits_use_the_server() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let project = server.directory.path().join("server-project");
    let trunk = project.join("trunk");
    let feature = project.join("feature");
    std::fs::create_dir_all(&trunk).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .arg(&trunk)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&trunk)
            .args(["worktree", "add", "--orphan", "-b", "feature"])
            .arg(&feature)
            .status()
            .unwrap()
            .success()
    );
    let profile_path = server.directory.path().join("devices.json");
    let mut runner = launch(profile_path.clone(), 1100.);
    assert!(!label_exists(&runner, "marcterm"));
    assert!(!label_exists(&runner, "Add device"));
    assert!(!label_exists(&runner, "Select device"));
    assert!(label_exists(&runner, "Add a device"));
    click_label(&mut runner, "Add a device");
    fill_input(&mut runner, "Build server", "Project server");
    fill_input(&mut runner, "http://127.0.0.1:8787", &server.endpoint);
    sign_in(&mut runner, &server.api_key);
    assert_eq!(
        block_on(DeviceProfile::load(&profile_path)).unwrap(),
        vec![server.profile("Project server")]
    );
    click_label(&mut runner, "Open Project");
    fill_input(
        &mut runner,
        "~/Projects/myproject",
        &project.display().to_string(),
    );
    click_label(&mut runner, "Add");
    wait_for(&mut runner, |runner| {
        paragraph_exists(runner, "feature")
            && terminal_count(runner) == 1
            && server.sessions().len() == 1
    });
    assert_eq!(PathBuf::from(&server.sessions()[0].cwd), trunk);
    let observer_path = profile_path.clone();
    let observer_key = server.api_key.clone();
    let observer_runtime = server.runtime.handle().clone();
    let observer = std::thread::spawn(move || {
        let _runtime_guard = observer_runtime.enter();
        let mut observer = launch(observer_path, 1100.);
        click_label(&mut observer, "Project server");
        sign_in(&mut observer, &observer_key);
        wait_for(&mut observer, |observer| {
            terminal_count(observer) == 1 && paragraph_exists(observer, "feature")
        });
    });
    wait_for(&mut runner, |_| observer.is_finished());
    observer.join().unwrap();
    assert_eq!(server.sessions().len(), 1);
    runner.poll_n(Duration::from_millis(20), 20);
    click_paragraph(&mut runner, "feature");
    wait_for(&mut runner, |_| {
        server.sessions().len() == 2
            && server
                .sessions()
                .iter()
                .any(|session| Path::new(&session.cwd) == feature)
    });
    wait_for(&mut runner, |runner| {
        !label_exists(runner, "Connecting to server…")
    });
    shortcut(&mut runner, "p", Modifiers::ALT);
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 2 && server.sessions().len() == 3
    });
    assert_eq!(
        server
            .sessions()
            .iter()
            .filter(|session| Path::new(&session.cwd) == feature)
            .count(),
        2
    );
    wait_for(&mut runner, |runner| {
        !label_exists(runner, "Connecting to server…")
    });
    shortcut(&mut runner, "t", Modifiers::CONTROL | Modifiers::SHIFT);
    wait_for(&mut runner, |_| server.sessions().len() == 4);
    wait_for(&mut runner, |runner| {
        !label_exists(runner, "Connecting to server…")
    });
    runner.write_text("printf 'workspace-%s\\n' ready");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |_| server.has_output("workspace-ready"));
    wait_for(&mut runner, |_| {
        server
            .directory
            .path()
            .join("session-workspaces")
            .join(&server.session_id)
            .join("layout.json")
            .is_file()
    });
    assert!(
        server
            .directory
            .path()
            .join("session-workspaces")
            .join(&server.session_id)
            .join("projects.json")
            .is_file()
    );
    let ids: Vec<_> = server
        .sessions()
        .into_iter()
        .map(|session| session.id)
        .collect();
    wait_for(&mut runner, |_| {
        std::fs::read_to_string(
            server
                .directory
                .path()
                .join("session-workspaces")
                .join(&server.session_id)
                .join("layout.json"),
        )
        .is_ok_and(|contents| ids.iter().all(|id| contents.contains(id)))
    });
    drop(runner);
    let deadline = Instant::now() + Duration::from_secs(5);
    while server
        .sessions()
        .iter()
        .any(|session| session.controller_attached)
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut runner = launch(profile_path, 1100.);
    click_label(&mut runner, "Project server");
    sign_in(&mut runner, &server.api_key);
    wait_for(&mut runner, |runner| {
        paragraph_exists(runner, "feature")
            && server
                .sessions()
                .iter()
                .all(|terminal| terminal.controller_attached)
            && !label_exists(runner, "Connecting to server…")
    });
    let stored: serde_json::Value = serde_json::from_slice(
        &std::fs::read(
            server
                .directory
                .path()
                .join("session-workspaces")
                .join(&server.session_id)
                .join("layout.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        stored["layout"]["snapshot"]["projects"][0]["tabs"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let restored: std::collections::HashSet<_> = server
        .sessions()
        .into_iter()
        .map(|session| session.id)
        .collect();
    assert_eq!(restored, ids.into_iter().collect());
}

#[test]
fn ctrl_wheel_resizes_only_the_desktop_terminal() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("wheel-zoom.json");
    block_on(DeviceProfile::save(&path, &[server.profile("Zoom server")])).unwrap();
    let mut runner = launch(path, 1100.);
    click_label(&mut runner, "Zoom server");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1
            && !label_exists(runner, "Connecting to server…")
            && server
                .sessions()
                .iter()
                .any(|session| session.controller_attached)
    });

    let terminal_area = runner
        .find(|node, element| {
            (element.accessibility().builder.role() == AccessibilityRole::Terminal)
                .then(|| node.layout().area.to_f64())
        })
        .expect("terminal area");
    let terminal_point = terminal_area.center();
    let outside = (2., 2.).into();
    assert!(!terminal_area.contains(outside));

    let control = |runner: &mut TestingRunner, held| {
        runner.send_event(PlatformEvent::Keyboard {
            name: if held {
                KeyboardEventName::KeyDown
            } else {
                KeyboardEventName::KeyUp
            },
            key: Key::Named(NamedKey::Control),
            code: Code::ControlLeft,
            modifiers: if held {
                Modifiers::CONTROL
            } else {
                Modifiers::empty()
            },
        });
        runner.sync_and_update();
    };
    let scroll = |runner: &mut TestingRunner, cursor, scroll: (f64, f64), source| {
        runner.send_event(PlatformEvent::Wheel {
            name: WheelEventName::Wheel,
            scroll: scroll.into(),
            cursor,
            delta: WheelDelta::Custom,
            source,
            phase: TouchPhase::Moved,
        });
        runner.sync_and_update();
    };
    let grid = || {
        let session = &server.sessions()[0];
        (session.rows, session.columns)
    };

    let initial_grid = grid();
    control(&mut runner, true);
    scroll(&mut runner, terminal_point, (0., 48.), WheelSource::Wheel);
    wait_for(&mut runner, |_| grid().0 < initial_grid.0);
    scroll(&mut runner, terminal_point, (0., -48.), WheelSource::Wheel);
    wait_for(&mut runner, |_| grid() == initial_grid);

    for (point, delta, source) in [
        (outside, (0., 48.), WheelSource::Wheel),
        (terminal_point, (48., 0.), WheelSource::Wheel),
        (terminal_point, (0., 48.), WheelSource::Momentum),
    ] {
        scroll(&mut runner, point, delta, source);
        runner.poll_n(Duration::from_millis(20), 8);
        assert_eq!(
            grid(),
            initial_grid,
            "unexpected zoom from {source:?} at {point:?}"
        );
    }

    control(&mut runner, false);
    scroll(&mut runner, terminal_point, (0., 48.), WheelSource::Wheel);
    runner.poll_n(Duration::from_millis(20), 8);
    assert_eq!(grid(), initial_grid, "wheel after Ctrl release zoomed");

    control(&mut runner, true);
    let mut focused = runner.run_in(|| Platform::get().current_window().is_app_focused);
    focused.set(false);
    runner.sync_and_update();
    focused.set(true);
    runner.sync_and_update();
    scroll(&mut runner, terminal_point, (0., 48.), WheelSource::Wheel);
    runner.poll_n(Duration::from_millis(20), 8);
    assert_eq!(grid(), initial_grid, "wheel after window refocus zoomed");
}

#[test]
#[cfg(unix)]
fn new_terminal_starts_with_its_measured_viewport_size() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let shell = directory.path().join("shell");
    let initial_size = shell.with_extension("size");
    std::fs::write(
        &shell,
        "#!/bin/sh\nstty size > \"$0.size\"\nprintf 'ready> '\nread command\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).unwrap();

    let server = Server::with_shell(Some(shell.to_string_lossy().into_owned()));
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("profiles.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Local server")],
    ))
    .unwrap();
    let mut runner = TestingRunner::new(
        move || DesktopShell {
            profile_path: path.clone(),
        },
        (1100., 900.).into(),
        |runner| {
            runner.provide_root_context(|| {
                Secrets::with_store(keyring_core::mock::Store::new().unwrap())
            });
        },
        1.,
    )
    .0;
    runner.sync_and_update();
    wait_for(&mut runner, |runner| label_exists(runner, "Local server"));
    click_label(&mut runner, "Local server");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1
            && !label_exists(runner, "Connecting to server…")
            && server.has_output("ready> ")
    });
    runner.poll_n(Duration::from_millis(20), 10);

    let sessions = server.sessions();
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    assert_ne!((session.rows, session.columns), (24, 80));

    let initial_size: Vec<u16> = std::fs::read_to_string(initial_size)
        .unwrap()
        .split_whitespace()
        .map(|dimension| dimension.parse().unwrap())
        .collect();
    assert_eq!(initial_size.len(), 2);
    assert_eq!(initial_size, [session.rows, session.columns]);
}

#[test]
#[cfg(unix)]
fn terminal_output_burst_reaches_the_latest_title() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let shell = directory.path().join("shell");
    std::fs::write(
        &shell,
        "#!/bin/sh\nprintf '\\033]2;waiting-for-burst\\007'\nread command\nhead -c 262144 /dev/zero | tr '\\000' x\nprintf '\\033]2;caught-up\\007'\nread command\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).unwrap();

    let server = Server::with_shell(Some(shell.to_string_lossy().into_owned()));
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("profiles.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Local server")],
    ))
    .unwrap();
    let mut runner = launch(path, 390.);
    click_label(&mut runner, "Local server");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && !label_exists(runner, "Connecting to server…")
    });

    let session = server.runtime.block_on(async {
        server
            .state
            .sessions
            .lock()
            .await
            .values()
            .next()
            .unwrap()
            .clone()
    });
    session.write(b"go\n").unwrap();
    wait_for(&mut runner, |runner| label_exists(runner, "caught-up"));
    assert_eq!(terminal_count(&runner), 1);
    assert!(!label_exists(&runner, "Connecting to server…"));
}

#[test]
#[cfg(feature = "simulate-android")]
fn android_keyboard_focus_and_toolbar_update_the_active_terminal() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("mobile.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Phone server")],
    ))
    .unwrap();
    let (mut runner, mut keyboard_height, requests) = launch_android(path);
    click_label(&mut runner, "Phone server");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "Session");
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && !label_exists(runner, "Connecting to server…")
    });
    runner.press_touch_at((100., 250.));
    runner.release_touch_at((100., 250.));
    runner.sync_and_update();
    assert!(*requests.peek() > 0);
    let role = runner.run_in(|| {
        Platform::get()
            .current_window()
            .focused_accessibility_node
            .peek()
            .role()
    });
    assert_eq!(role, AccessibilityRole::Terminal);
    runner.poll_n(Duration::from_millis(20), 10);
    let terminal_area = |runner: &TestingRunner| {
        runner
            .find(|node, element| {
                (element.accessibility().builder.role() == AccessibilityRole::Terminal)
                    .then(|| node.layout().area)
            })
            .expect("terminal surface")
    };
    let size = (server.sessions()[0].rows, server.sessions()[0].columns);
    runner.run_in(|| keyboard_height.set(250.));
    runner.poll_n(Duration::from_millis(20), 8);
    wait_for(&mut runner, |_| server.sessions()[0].rows < size.0);
    assert_eq!(server.sessions()[0].columns, size.1);
    runner.write_text("printf 'keyboard-%s\\n' visible");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |_| server.has_output("keyboard-visible"));
    runner.run_in(|| keyboard_height.set(0.));
    runner.poll_n(Duration::from_millis(20), 10);
    assert_eq!(
        (server.sessions()[0].rows, server.sessions()[0].columns),
        size
    );
    let terminal_focus = runner.run_in(|| {
        *Platform::get()
            .current_window()
            .focused_accessibility_id
            .peek()
    });
    for title in [
        "Fit", "Preserve", "Up", "Down", "Left", "Right", "Tab", "Esc", "Ctrl-C",
    ] {
        let area = runner
            .find(|node, element| {
                ((Label::try_downcast(element).is_some_and(|label| label.text == title)
                    || element.accessibility().builder.label() == Some(title))
                    && node.is_visible())
                .then(|| node.layout().area)
            })
            .unwrap_or_else(|| panic!("Missing toolbar control: {title}"));
        let point = area.center().to_f64();
        runner.press_touch_at(point);
        assert_eq!(
            runner.run_in(|| *Platform::get()
                .current_window()
                .focused_accessibility_id
                .peek()),
            terminal_focus,
            "Touch down on {title}"
        );
        runner.release_touch_at(point);
        runner.poll_n(Duration::from_millis(1), 3);
        assert_eq!(
            runner.run_in(|| *Platform::get()
                .current_window()
                .focused_accessibility_id
                .peek()),
            terminal_focus,
            "Touch release on {title}"
        );
        if title == "Fit" {
            wait_for(&mut runner, |runner| label_exists(runner, "Preserve"));
        }
        if title == "Preserve" {
            wait_for(&mut runner, |runner| label_exists(runner, "Fit"));
        }
    }
    click_label(&mut runner, "Split");
    wait_for(&mut runner, |_| server.sessions().len() == 2);
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Panel 1") && label_exists(runner, "Panel 2")
    });
    let ids: std::collections::HashSet<_> = server
        .sessions()
        .into_iter()
        .map(|session| session.id)
        .collect();
    click_label(&mut runner, "Panel 1");
    wait_for(&mut runner, |runner| {
        !label_exists(runner, "Connecting to server…")
    });
    let point = terminal_area(&runner).center().to_f64();
    runner.press_touch_at(point);
    runner.release_touch_at(point);
    runner.sync_and_update();
    assert_eq!(
        runner.run_in(|| Platform::get()
            .current_window()
            .focused_accessibility_node
            .peek()
            .role()),
        AccessibilityRole::Terminal
    );
    runner.write_text("printf 'mobile-%s\\n' ready");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |_| server.has_output("mobile-ready"));
    for (name, code, text, modifiers, expected) in [
        ("IME", Code::Unidentified, "\n", Modifiers::empty(), "0d"),
        ("ANDROID", Code::Enter, "\n", Modifiers::empty(), "0d"),
        ("NUMPAD", Code::NumpadEnter, "\n", Modifiers::empty(), "0d"),
        ("CTRL", Code::KeyJ, "j", Modifiers::CONTROL, "0a"),
        ("ANDROID_CTRL", Code::KeyJ, "\n", Modifiers::CONTROL, "0a"),
        (
            "UNKNOWN_CTRL",
            Code::Unidentified,
            "\n",
            Modifiers::CONTROL,
            "0a",
        ),
    ] {
        runner.write_text(format!("stty raw -echo; printf '{name}_%s' READY; dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n'; stty sane; printf '{name}_%s' DONE"));
        runner.press_key(Key::Named(NamedKey::Enter));
        wait_for(&mut runner, |_| server.has_output(&format!("{name}_READY")));
        runner.send_event(PlatformEvent::Keyboard {
            name: KeyboardEventName::KeyDown,
            key: Key::Character(text.into()),
            code,
            modifiers,
        });
        runner.sync_and_update();
        wait_for(&mut runner, |_| {
            server.has_output(&format!("{name}_READY{expected}{name}_DONE"))
        });
    }
    click_label(&mut runner, "Panel 2");
    assert_eq!(terminal_count(&runner), 1);
    assert_eq!(
        server
            .sessions()
            .into_iter()
            .map(|session| session.id)
            .collect::<std::collections::HashSet<_>>(),
        ids
    );
}

#[test]
fn original_workspace_and_sessions_survive_switching_servers() {
    let first = Server::new();
    let _runtime_guard = first.runtime.enter();
    let second = Server::new();
    let path = first.directory.path().join("multiple.json");
    block_on(DeviceProfile::save(
        &path,
        &[first.profile("Device Alpha"), second.profile("Device Beta")],
    ))
    .unwrap();
    let mut runner = launch(path, 1100.);
    click_label(&mut runner, "Device Alpha");
    sign_in(&mut runner, &first.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && first.sessions().len() == 1
    });
    let first_id = first.sessions()[0].id.clone();
    let picker = runner
        .find(|node, element| {
            (element.accessibility().builder.role() == AccessibilityRole::ListBox)
                .then(|| node.layout().area)
        })
        .expect("desktop workspace device picker");
    let start = picker.center().to_f64();
    let end = (start.x + 12., start.y);
    runner.move_cursor_to(start);
    runner.send_event(PlatformEvent::Mouse {
        name: MouseEventName::MouseDown,
        cursor: start,
        button: Some(MouseButton::Left),
    });
    runner.sync_and_update();
    runner.move_cursor_to(end);
    runner.sync_and_update();
    runner.send_event(PlatformEvent::Mouse {
        name: MouseEventName::MouseUp,
        cursor: end.into(),
        button: Some(MouseButton::Left),
    });
    runner.sync_and_update();
    assert!(!label_exists(&runner, "Device Beta"));

    click_last_label(&mut runner, "Device Alpha");
    wait_for(&mut runner, |runner| label_exists(runner, "Device Beta"));
    runner.poll_n(Duration::from_millis(10), 12);
    assert!(!label_exists(&runner, "Disconnect device"));
    click_label(&mut runner, "Device Beta");
    sign_in(&mut runner, &second.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && second.sessions().len() == 1
    });
    click_last_label(&mut runner, "Device Beta");
    wait_for(&mut runner, |runner| label_exists(runner, "Device Alpha"));
    click_label(&mut runner, "Device Alpha");
    wait_for(&mut runner, |runner| terminal_count(runner) == 1);
    assert_eq!(first.sessions().len(), 1);
    assert_eq!(first.sessions()[0].id, first_id);
    assert!(!first.sessions()[0].exited);
    assert!(first.sessions()[0].controller_attached);
    assert_eq!(second.sessions().len(), 1);
    assert!(!second.sessions()[0].exited);
    click_last_label(&mut runner, "Device Alpha");
    wait_for(&mut runner, |runner| label_exists(runner, "Manage devices"));
    click_label(&mut runner, "Manage devices");
    wait_for(&mut runner, |runner| label_exists(runner, "Your devices"));
    let disconnect_count = |runner: &TestingRunner| {
        runner
            .find_many(|_, element| {
                element
                    .accessibility()
                    .builder
                    .label()
                    .is_some_and(|label| label.starts_with("Disconnect "))
                    .then_some(())
            })
            .len()
    };
    assert_eq!(disconnect_count(&runner), 2);
    click_action(&mut runner, "Disconnect Device Beta");
    wait_for(&mut runner, |runner| {
        disconnect_count(runner) == 1 && !second.sessions()[0].controller_attached
    });
    assert!(!first.sessions()[0].exited);
    assert!(!second.sessions()[0].exited);

    click_label(&mut runner, "Device Alpha");
    wait_for(&mut runner, |runner| terminal_count(runner) == 1);
    assert_eq!(first.sessions()[0].id, first_id);
    manage_sessions(&mut runner);
    assert_eq!(terminal_count(&runner), 0);
}

#[test]
fn reopening_the_only_client_automatically_controls_its_existing_terminal() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("reopen-control.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Reopened server")],
    ))
    .unwrap();
    let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
    let mut runner = launch_with_secrets(path.clone(), 1100., secrets.clone());
    click_label(&mut runner, "Reopened server");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1
            && server.sessions().len() == 1
            && server.sessions()[0].controller_attached
            && !label_exists(runner, "Connecting to server…")
            && secrets.load(&server.id).unwrap().is_some()
    });
    let session = server.sessions().remove(0);
    drop(runner);
    let deadline = Instant::now() + Duration::from_secs(5);
    while server.sessions()[0].controller_attached {
        assert!(
            Instant::now() < deadline,
            "Closed client must release its controller"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let mut runner = launch_with_secrets(path, 1100., secrets);
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Connected")
    });
    click_label(&mut runner, "Reopened server");
    let session_action = format!("Open session {}", server.session_id);
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, &session_action)
    });
    click_action(&mut runner, &session_action);
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1
            && server.sessions()[0].controller_attached
            && !label_exists(runner, "Connecting to server…")
    });
    assert!(!label_exists(&runner, "Take control"));
    assert!(!label_exists(&runner, "Read-only terminal"));
    assert_eq!(server.sessions()[0].id, session.id);
    assert_eq!(server.sessions().len(), 1);
    runner.click_at((600., 300.));
    runner.write_text("printf 'reopened-%s\\n' control");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |_| server.has_output("reopened-control"));
}

#[test]
#[cfg(unix)]
fn desktop_bot_handoff_keeps_the_same_pty() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    server.runtime.block_on(async {
        let connection = Connection::connect(&server.endpoint, &server.api_key, Some(&server.id))
            .await
            .unwrap();
        connection
            .create_agent_profile(&AgentProfileDraft {
                name: "Handoff reviewer".into(),
                icon: None,
                icon_color: None,
                executable: "/bin/sh".into(),
                args: vec![],
            })
            .await
            .unwrap();
    });
    let path = server.directory.path().join("bot-handoff.json");
    block_on(DeviceProfile::save(&path, &[server.profile("Bot host")])).unwrap();

    let mut first = launch(path.clone(), 1100.);
    click_label(&mut first, "Bot host");
    sign_in(&mut first, &server.api_key);
    wait_for(&mut first, |runner| {
        label_exists(runner, "Handoff reviewer")
    });
    let profile = first
        .find(|node, element| {
            Label::try_downcast(element)
                .filter(|label| label.text == "Handoff reviewer")
                .map(|_| node.layout().area.center().to_f64())
        })
        .unwrap();
    first.move_cursor_to(profile);
    wait_for(&mut first, |runner| device_status_exists(runner, "Run bot"));
    click_action(&mut first, "Run bot");
    wait_for(&mut first, |runner| {
        terminal_count(runner) == 1
            && server.sessions().len() == 1
            && server.sessions()[0].controller_attached
    });
    let terminal_id = server.sessions()[0].id.clone();

    let mut second = launch(path, 1100.);
    click_label(&mut second, "Bot host");
    sign_in(&mut second, &server.api_key);
    wait_for(&mut second, |runner| {
        device_status_exists(runner, "Bot session: Handoff reviewer")
    });
    click_action(&mut second, "Bot session: Handoff reviewer");
    wait_for(&mut second, |runner| label_exists(runner, "Take control"));
    assert!(!label_exists(&first, "Take control"));
    click_label(&mut second, "Take control");
    wait_for(&mut first, |runner| label_exists(runner, "Take control"));
    wait_for(&mut second, |runner| {
        !label_exists(runner, "Take control") && !label_exists(runner, "Taking control…")
    });
    assert!(server.sessions()[0].controller_attached);
    assert_eq!(server.sessions().len(), 1);
    assert_eq!(server.sessions()[0].id, terminal_id);
}

#[test]
fn observed_terminal_can_take_control_and_fit_its_own_viewport() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let connection = server
        .runtime
        .block_on(Connection::connect(
            &server.endpoint,
            &server.api_key,
            Some(&server.id),
        ))
        .unwrap()
        .for_workspace_session(&server.session_id)
        .unwrap();
    let session = server
        .runtime
        .block_on(connection.create_session(None))
        .unwrap();
    let original = server
        .runtime
        .block_on(connection.terminal(session.id.clone(), false))
        .unwrap();
    let control = server.runtime.block_on(connection.control());
    server
        .runtime
        .block_on(control.send_workspace_command(WorkspaceCommand::OpenTab {
            project: None,
            tab: WorkspaceTab {
                id: TabId::new(),
                custom_title: Some("Observed terminal".into()),
                worktree: None,
                group: None,
                active_leaf: 0,
                layout: WorkspacePanel::Leaf {
                    session_id: session.id.clone(),
                    cwd: Some(PathBuf::from(&session.cwd)),
                    agent: None,
                },
            },
        }))
        .unwrap();
    let path = server.directory.path().join("take-control.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Phone controller")],
    ))
    .unwrap();
    let mut runner = launch(path, 390.);
    wait_for(&mut runner, |_| {
        original
            .events
            .try_recv()
            .is_ok_and(|event| matches!(event, StreamEvent::Ready))
    });
    original
        .commands
        .send_blocking(StreamCommand::Resize {
            rows: 37,
            columns: 120,
        })
        .unwrap();
    wait_for(&mut runner, |_| server.sessions()[0].columns == 120);
    click_label(&mut runner, "Phone controller");
    sign_in(&mut runner, &server.api_key);
    wait_for(&mut runner, |runner| label_exists(runner, "Take control"));
    assert_eq!(server.sessions()[0].columns, 120);
    let focused_panel = runner.run_in(|| {
        *Platform::get()
            .current_window()
            .focused_accessibility_id
            .peek()
    });
    click_label(&mut runner, "Take control");
    wait_for(&mut runner, |runner| {
        !label_exists(runner, "Read-only terminal")
            && !label_exists(runner, "Taking control…")
            && server.sessions()[0].columns < 120
    });
    assert!(
        runner
            .find(|_, element| {
                (element.accessibility().builder.label() == Some("Read-only mode")).then_some(())
            })
            .is_none()
    );
    wait_for(&mut runner, |_| {
        original
            .events
            .try_recv()
            .is_ok_and(|event| matches!(event, StreamEvent::ControlChanged(false)))
    });
    assert_eq!(
        runner.run_in(|| *Platform::get()
            .current_window()
            .focused_accessibility_id
            .peek()),
        focused_panel
    );
    runner.write_text("printf 'claimed-%s\\n' ready");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |_| server.has_output("claimed-ready"));
    assert_eq!(server.sessions().len(), 1);
    assert_eq!(server.sessions()[0].id, session.id);
    assert!(server.sessions()[0].controller_attached);
}

#[test]
#[cfg(feature = "simulate-android")]
fn simulated_android_context_menu_can_close_and_sleep() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("mobile-close.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Touch server")],
    ))
    .unwrap();
    let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
    secrets.save(&server.id, &server.api_key).unwrap();
    let (mut runner, _, _) = launch_android_with_secrets(path, secrets);
    click_label(&mut runner, "Touch server");
    click_label(&mut runner, "Test session");
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1
            && server.sessions().len() == 1
            && !label_exists(runner, "Connecting to server…")
    });
    runner.poll_n(Duration::from_millis(10), 25);
    click_action(&mut runner, "Back");
    let open_menu = |runner: &mut TestingRunner, title: &str| {
        runner.poll_n(Duration::from_millis(10), 25);
        let area = runner
            .find(|node, element| {
                (element.accessibility().builder.label() == Some(title) && node.is_visible())
                    .then(|| node.layout().area)
            })
            .unwrap();
        let point = area.center().to_f64();
        runner.move_cursor_to(point);
        runner.sync_and_update();
        for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
            runner.send_event(PlatformEvent::Mouse {
                name,
                cursor: point,
                button: Some(MouseButton::Right),
            });
            runner.sync_and_update();
        }
    };
    open_menu(&mut runner, "Open terminal");
    click_label(&mut runner, "Close");
    wait_for(&mut runner, |_| server.sessions().is_empty());

    let project = server.directory.path().join("touch-project");
    let trunk = project.join("trunk");
    std::fs::create_dir_all(&trunk).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .arg(&trunk)
            .status()
            .unwrap()
            .success()
    );
    server.runtime.block_on(async {
        let connection = Connection::connect(&server.endpoint, &server.api_key, Some(&server.id))
            .await
            .unwrap()
            .for_workspace_session(&server.session_id)
            .unwrap();
        let control = connection.control().await;
        let session = connection
            .create_session(Some(trunk.display().to_string()))
            .await
            .unwrap();
        control
            .send_workspace_command(WorkspaceCommand::OpenProject {
                root: project.clone(),
            })
            .await
            .unwrap();
        control
            .send_workspace_command(WorkspaceCommand::OpenTab {
                project: Some(project),
                tab: WorkspaceTab {
                    id: TabId::new(),
                    worktree: Some(trunk.clone()),
                    custom_title: None,
                    group: None,
                    active_leaf: 0,
                    layout: WorkspacePanel::Leaf {
                        cwd: Some(trunk),
                        session_id: session.id,
                        agent: None,
                    },
                },
            })
            .await
            .unwrap();
    });
    wait_for(&mut runner, |runner| {
        device_status_exists(runner, "Open terminal")
    });
    open_menu(&mut runner, "Open terminal");
    assert!(label_exists(&runner, "Sleep"));
    click_label(&mut runner, "Sleep");
    wait_for(&mut runner, |_| server.sessions().is_empty());
    runner.poll_n(Duration::from_millis(10), 25);
    assert!(label_exists(&runner, "No open terminals."));
    assert!(!label_exists(&runner, "Sleep"));
}

#[test]
#[cfg(unix)]
fn desktop_sidebar_tab_menu_requires_right_click_instead_of_long_press() {
    let server = Server::with_shell(Some("/bin/sh".into()));
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("hold-tab.json");
    block_on(DeviceProfile::save(&path, &[server.profile("Hold server")])).unwrap();
    let mut runner = launch(path, 1100.);
    click_label(&mut runner, "Hold server");
    sign_in(&mut runner, &server.api_key);
    click_action(&mut runner, "New tab");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && server.sessions().len() == 1
    });
    let connection = server
        .runtime
        .block_on(Connection::connect(
            &server.endpoint,
            &server.api_key,
            Some(&server.id),
        ))
        .unwrap()
        .for_workspace_session(&server.session_id)
        .unwrap();
    wait_for(&mut runner, |_| {
        server
            .runtime
            .block_on(connection.workspace_layout())
            .unwrap()
            .snapshot
            .is_some_and(|snapshot| {
                snapshot["loose_tabs"][0]["layout"]["Leaf"]["session_id"].is_string()
            })
    });
    wait_for(&mut runner, |runner| label_exists(runner, "Terminal"));
    let point = runner
        .find(|node, element| {
            Label::try_downcast(element)
                .filter(|label| label.text == "Terminal" && node.is_visible())
                .map(|_| node.layout().area.center().to_f64())
        })
        .unwrap();
    let session_id = server.sessions()[0].id.clone();
    runner.press_at(point);
    runner.poll_n(Duration::from_millis(10), 60);
    assert!(!label_exists(&runner, "Rename"));
    runner.release_at(point);
    runner.sync_and_update();
    assert!(!label_exists(&runner, "Rename"));

    let open_menu = |runner: &mut TestingRunner, title: &str| {
        runner.poll_n(Duration::from_millis(10), 25);
        let point = runner
            .find(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == title)
                    .map(|_| node.layout().area.center().to_f64())
            })
            .unwrap();
        runner.move_cursor_to(point);
        runner.sync_and_update();
        for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
            runner.send_event(PlatformEvent::Mouse {
                name,
                cursor: point,
                button: Some(MouseButton::Right),
            });
            runner.sync_and_update();
        }
    };
    let replace_title = |runner: &mut TestingRunner, title: &str| {
        shortcut(
            runner,
            "a",
            if cfg!(target_os = "macos") {
                Modifiers::META
            } else {
                Modifiers::CONTROL
            },
        );
        runner.write_text(title);
        runner.sync_and_update();
    };

    open_menu(&mut runner, "Terminal");
    assert!(label_exists(&runner, "Rename"));
    assert!(label_exists(&runner, "Close"));
    click_label(&mut runner, "Rename");
    runner.write_text("Renamed terminal");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Renamed terminal")
    });

    open_menu(&mut runner, "Renamed terminal");
    click_label(&mut runner, "Rename");
    replace_title(&mut runner, "Discarded terminal");
    runner.press_key(Key::Named(NamedKey::Escape));
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Renamed terminal")
    });
    assert!(!label_exists(&runner, "Discarded terminal"));

    open_menu(&mut runner, "Renamed terminal");
    click_label(&mut runner, "Rename");
    replace_title(&mut runner, "Blurred terminal");
    runner.click_at((600., 300.));
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Blurred terminal")
    });

    open_menu(&mut runner, "Blurred terminal");
    click_label(&mut runner, "New group");
    wait_for(&mut runner, |runner| label_exists(runner, "Group"));
    open_menu(&mut runner, "Group");
    click_label(&mut runner, "Rename");
    replace_title(&mut runner, "Renamed group");
    runner.click_at((600., 300.));
    wait_for(&mut runner, |runner| label_exists(runner, "Renamed group"));

    open_menu(&mut runner, "Renamed group");
    click_label(&mut runner, "Rename");
    replace_title(&mut runner, "Discarded group");
    runner.press_key(Key::Named(NamedKey::Escape));
    wait_for(&mut runner, |runner| label_exists(runner, "Renamed group"));
    assert!(!label_exists(&runner, "Discarded group"));

    open_menu(&mut runner, "Renamed group");
    click_label(&mut runner, "Rename");
    replace_title(&mut runner, "Committed group");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |runner| {
        label_exists(runner, "Committed group")
    });
    assert_eq!(server.sessions().len(), 1);
    assert_eq!(server.sessions()[0].id, session_id);
}

#[test]
fn connected_clients_share_new_splits_concurrent_edits_and_panel_closures() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let phone_path = server.directory.path().join("phone.json");
    let desktop_path = server.directory.path().join("desktop.json");
    block_on(DeviceProfile::save(&phone_path, &[server.profile("Phone")])).unwrap();
    block_on(DeviceProfile::save(
        &desktop_path,
        &[server.profile("Desktop")],
    ))
    .unwrap();
    fn open_panel_menu(runner: &mut TestingRunner) {
        runner.poll_n(Duration::from_millis(20), 15);
        let point = runner
            .find(|node, element| {
                (element as &dyn std::any::Any)
                    .is::<freya::terminal::Terminal>()
                    .then(|| node.layout().area.center().to_f64())
            })
            .unwrap();
        for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
            runner.send_event(PlatformEvent::Mouse {
                name,
                cursor: point,
                button: Some(MouseButton::Right),
            });
            runner.sync_and_update();
        }
    }
    fn add_phone_panel(runner: &mut TestingRunner) {
        shortcut(runner, "=", Modifiers::ALT);
    }
    let mut runner = launch(phone_path, 1100.);
    click_label(&mut runner, "Phone");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && server.sessions().len() == 1
    });
    let original_id = server.sessions()[0].id.clone();
    let panels = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observers = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (commands, receiver) = std::sync::mpsc::channel::<Option<&str>>();
    let desktop_panels = panels.clone();
    let desktop_observers = observers.clone();
    let desktop_key = server.api_key.clone();
    let desktop_runtime = server.runtime.handle().clone();
    let desktop = std::thread::spawn(move || {
        let _runtime_guard = desktop_runtime.enter();
        let mut desktop = launch(desktop_path, 1100.);
        click_label(&mut desktop, "Desktop");
        sign_in(&mut desktop, &desktop_key);
        loop {
            desktop.poll_n(Duration::from_millis(10), 1);
            match receiver.try_recv() {
                Ok(Some(action)) => {
                    open_panel_menu(&mut desktop);
                    click_label(&mut desktop, action);
                }
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            desktop_panels.store(
                terminal_count(&desktop),
                std::sync::atomic::Ordering::SeqCst,
            );
            desktop_observers.store(
                desktop
                    .find_many(|_, element| {
                        Label::try_downcast(element)
                            .filter(|label| label.text == "Read-only terminal")
                            .map(|_| ())
                    })
                    .len(),
                std::sync::atomic::Ordering::SeqCst,
            );
        }
    });
    wait_for(&mut runner, |_| {
        panels.load(std::sync::atomic::Ordering::SeqCst) == 1
            && observers.load(std::sync::atomic::Ordering::SeqCst) == 1
    });
    add_phone_panel(&mut runner);
    wait_for(&mut runner, |_| {
        panels.load(std::sync::atomic::Ordering::SeqCst) == 2 && server.sessions().len() == 2
    });
    add_phone_panel(&mut runner);
    commands.send(Some("Split vertically")).unwrap();
    wait_for(&mut runner, |runner| {
        panels.load(std::sync::atomic::Ordering::SeqCst) == 4
            && terminal_count(runner) == 4
            && server.sessions().len() == 4
    });
    wait_for(&mut runner, |_| {
        observers.load(std::sync::atomic::Ordering::SeqCst) == 3
    });
    assert!(
        server
            .sessions()
            .iter()
            .all(|session| session.controller_attached)
    );
    let ids: std::collections::HashSet<_> = server
        .sessions()
        .into_iter()
        .map(|session| session.id)
        .collect();
    runner.click_at((100., 250.));
    runner.sync_and_update();
    runner.write_text("printf 'phone-sync-%s\\n' ready");
    runner.press_key(Key::Named(NamedKey::Enter));
    wait_for(&mut runner, |_| server.has_output("phone-sync-ready"));
    open_panel_menu(&mut runner);
    click_label(&mut runner, "Close");
    wait_for(&mut runner, |runner| {
        panels.load(std::sync::atomic::Ordering::SeqCst) == 3
            && terminal_count(runner) == 3
            && server.sessions().len() == 3
    });
    let mut remaining = ids;
    remaining.remove(&original_id);
    assert_eq!(
        server
            .sessions()
            .into_iter()
            .map(|session| session.id)
            .collect::<std::collections::HashSet<_>>(),
        remaining
    );
    assert!(
        server
            .sessions()
            .iter()
            .all(|session| session.controller_attached)
    );
    commands.send(None).unwrap();
    desktop.join().unwrap();
}

#[test]
fn panel_expansion_preserves_layout_and_terminal_sessions() {
    let server = Server::new();
    let _runtime_guard = server.runtime.enter();
    let path = server.directory.path().join("expand-panels.json");
    block_on(DeviceProfile::save(
        &path,
        &[server.profile("Expand server")],
    ))
    .unwrap();
    let mut runner = launch(path, 1100.);
    click_label(&mut runner, "Expand server");
    sign_in(&mut runner, &server.api_key);
    click_label(&mut runner, "New Terminal");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && !label_exists(runner, "Connecting to server…")
    });

    let panels = |runner: &TestingRunner| {
        runner.find_many(|node, element| {
            (element.accessibility().builder.role() == AccessibilityRole::Terminal)
                .then_some(element.accessibility().a11y_id)
                .flatten()
                .map(|id| (id, node.layout().area))
        })
    };
    let open_menu = |runner: &mut TestingRunner, point: CursorPoint| {
        runner.move_cursor_to(point);
        runner.sync_and_update();
        for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
            runner.send_event(PlatformEvent::Mouse {
                name,
                cursor: point,
                button: Some(MouseButton::Right),
            });
            runner.sync_and_update();
        }
    };
    runner.poll_n(Duration::from_millis(10), 30);
    let point = panels(&runner)[0].1.center().to_f64();
    open_menu(&mut runner, point);
    click_label(&mut runner, "Split vertically");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 2 && !label_exists(runner, "Connecting to server…")
    });
    runner.poll_n(Duration::from_millis(10), 30);
    let original = panels(&runner);
    let (selected, original_area) = original[0];
    let session_ids: HashSet<_> = server
        .sessions()
        .into_iter()
        .map(|session| session.id)
        .collect();
    for dismissal in ["menu", "backdrop", "escape"] {
        let point = panels(&runner)
            .into_iter()
            .find(|(id, _)| *id == selected)
            .unwrap()
            .1
            .center()
            .to_f64();
        open_menu(&mut runner, point);
        click_label(&mut runner, "Expand");
        runner.poll_n(Duration::from_millis(10), 35);
        let expanded = panels(&runner)
            .into_iter()
            .find(|(id, _)| *id == selected)
            .unwrap()
            .1;
        assert_eq!(terminal_count(&runner), 2);
        assert!(
            expanded.width() > original_area.width() || expanded.height() > original_area.height()
        );
        match dismissal {
            "menu" => {
                open_menu(&mut runner, expanded.center().to_f64());
                assert!(!label_exists(&runner, "Expand"));
                click_label(&mut runner, "Shrink");
            }
            "backdrop" => {
                runner.click_at((5., 5.));
                runner.sync_and_update();
            }
            "escape" => runner.press_key(Key::Named(NamedKey::Escape)),
            _ => unreachable!(),
        }
        runner.poll_n(Duration::from_millis(10), 35);
        let restored = panels(&runner);
        for (id, _) in &original {
            assert!(restored.iter().any(|(panel_id, _)| panel_id == id));
        }
        let restored_area = restored.iter().find(|(id, _)| *id == selected).unwrap().1;
        assert!(
            (restored_area.width() - original_area.width()).abs() < 1.
                && (restored_area.height() - original_area.height()).abs() < 1.,
            "Panel did not return to its original size after {dismissal} dismissal"
        );
        assert_eq!(
            server
                .sessions()
                .into_iter()
                .map(|session| session.id)
                .collect::<HashSet<_>>(),
            session_ids
        );
    }

    let point = panels(&runner)
        .into_iter()
        .find(|(id, _)| *id == selected)
        .unwrap()
        .1
        .center()
        .to_f64();
    open_menu(&mut runner, point);
    click_label(&mut runner, "Expand");
    runner.poll_n(Duration::from_millis(10), 30);
    shortcut(
        &mut runner,
        "t",
        Modifiers::ctrl_or_meta() | Modifiers::SHIFT,
    );
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1
            && server.sessions().len() == 3
            && !label_exists(runner, "Connecting to server…")
    });
    let new_panel = panels(&runner)[0].0;
    runner.send_event(PlatformEvent::Keyboard {
        name: KeyboardEventName::KeyDown,
        key: Key::Character("b".into()),
        code: Code::KeyB,
        modifiers: Modifiers::ALT,
    });
    let original_visible = |runner: &TestingRunner| {
        let visible = panels(runner);
        visible.len() == original.len()
            && original
                .iter()
                .all(|(id, _)| visible.iter().any(|(visible_id, _)| visible_id == id))
    };
    let new_visible = |runner: &TestingRunner| {
        let visible = panels(runner);
        visible.len() == 1 && visible[0].0 == new_panel
    };
    click_label(&mut runner, "1");
    wait_for(&mut runner, original_visible);
    for button in [MouseButton::Back, MouseButton::Forward] {
        runner.send_event(PlatformEvent::Mouse {
            name: MouseEventName::MouseUp,
            cursor: (5., 5.).into(),
            button: Some(button),
        });
        wait_for(&mut runner, |runner| {
            if button == MouseButton::Back {
                new_visible(runner)
            } else {
                original_visible(runner)
            }
        });
    }
    runner.click_at(panels(&runner)[0].1.center().to_f64());
    runner.sync_and_update();
    runner.send_event(PlatformEvent::Keyboard {
        name: KeyboardEventName::KeyDown,
        key: Key::Named(NamedKey::Tab),
        code: Code::Tab,
        modifiers: Modifiers::CONTROL,
    });
    wait_for(&mut runner, new_visible);
    runner.click_at(panels(&runner)[0].1.center().to_f64());
    runner.sync_and_update();
    shortcut(
        &mut runner,
        "w",
        Modifiers::ctrl_or_meta() | Modifiers::SHIFT,
    );
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 2 && server.sessions().len() == 2
    });
    runner.poll_n(Duration::from_millis(10), 30);
    for (id, _) in &original {
        assert!(panels(&runner).iter().any(|(panel_id, _)| panel_id == id));
    }

    let point = panels(&runner)
        .into_iter()
        .find(|(id, _)| *id == selected)
        .unwrap()
        .1
        .center()
        .to_f64();
    open_menu(&mut runner, point);
    click_label(&mut runner, "Expand");
    runner.poll_n(Duration::from_millis(10), 30);
    let point = panels(&runner)
        .into_iter()
        .find(|(id, _)| *id == selected)
        .unwrap()
        .1
        .center()
        .to_f64();
    open_menu(&mut runner, point);
    click_label(&mut runner, "Close");
    wait_for(&mut runner, |runner| {
        terminal_count(runner) == 1 && server.sessions().len() == 1
    });
    runner.poll_n(Duration::from_millis(10), 30);
    let remaining = panels(&runner);
    assert_eq!(remaining.len(), 1);
    assert_ne!(remaining[0].0, selected);
    let (panel_id, area) = remaining[0];
    open_menu(&mut runner, area.center().to_f64());
    assert!(label_exists(&runner, "Expand"));
    assert!(!label_exists(&runner, "Shrink"));
    click_label(&mut runner, "Expand");

    for (index, split) in ["Split vertically", "Split horizontally"]
        .into_iter()
        .enumerate()
    {
        let panel_area = |runner: &TestingRunner| {
            panels(runner)
                .into_iter()
                .find(|(id, _)| *id == panel_id)
                .unwrap()
                .1
        };
        runner.poll_n(Duration::from_millis(10), 30);
        let expanded = panel_area(&runner);
        open_menu(&mut runner, expanded.center().to_f64());
        assert!(label_exists(&runner, "Shrink"));
        click_label(&mut runner, split);
        wait_for(&mut runner, |runner| terminal_count(runner) == index + 2);
        let point = panel_area(&runner).center().to_f64();
        open_menu(&mut runner, point);
        assert!(!label_exists(&runner, "Shrink"));
        if index == 0 {
            click_label(&mut runner, "Expand");
        }
    }
}

#[test]
#[cfg(feature = "simulate-android")]
fn android_selects_each_leaf_of_a_desktop_split_without_changing_the_layout() {
    let server = Server::new();
    let _guard = server.runtime.enter();
    let desktop_path = server.directory.path().join("desktop-split.json");
    let phone_path = server.directory.path().join("android-split.json");
    block_on(DeviceProfile::save(
        &desktop_path,
        &[server.profile("Desktop server")],
    ))
    .unwrap();
    block_on(DeviceProfile::save(
        &phone_path,
        &[server.profile("Android server")],
    ))
    .unwrap();
    let connection = server
        .runtime
        .block_on(Connection::connect(
            &server.endpoint,
            &server.api_key,
            Some(&server.id),
        ))
        .unwrap()
        .for_workspace_session(&server.session_id)
        .unwrap();

    let mut desktop = launch(desktop_path, 1100.);
    click_label(&mut desktop, "Desktop server");
    sign_in(&mut desktop, &server.api_key);
    click_label(&mut desktop, "New Terminal");
    wait_for(&mut desktop, |runner| {
        terminal_count(runner) == 1 && server.sessions().len() == 1
    });
    desktop.click_at((640., 350.));
    shortcut(&mut desktop, "=", Modifiers::ALT);
    wait_for(&mut desktop, |runner| {
        terminal_count(runner) == 2 && server.sessions().len() == 2
    });
    wait_for(&mut desktop, |_| {
        server
            .runtime
            .block_on(connection.workspace_layout())
            .unwrap()
            .snapshot
            .is_some_and(|snapshot| snapshot["loose_tabs"][0]["layout"]["Horizontal"].is_array())
    });
    let layout = server
        .runtime
        .block_on(connection.workspace_layout())
        .unwrap();
    let ids = server
        .sessions()
        .into_iter()
        .map(|session| session.id)
        .collect::<HashSet<_>>();

    let (mut phone, _, keyboard_requests) = launch_android(phone_path);
    click_label(&mut phone, "Android server");
    sign_in(&mut phone, &server.api_key);
    let panel_id = |runner: &TestingRunner| {
        runner.find(|_, element| {
            (element.accessibility().builder.role() == AccessibilityRole::Terminal)
                .then_some(element.accessibility().a11y_id)
                .flatten()
        })
    };
    wait_for(&mut phone, |runner| {
        device_status_exists(runner, "Open terminal")
    });
    click_action(&mut phone, "Open terminal");
    click_label(&mut phone, "Panel 1");
    wait_for(&mut phone, |runner| panel_id(runner).is_some());
    let first = panel_id(&phone).unwrap();
    click_label(&mut phone, "Panel 2");
    wait_for(&mut phone, |runner| {
        panel_id(runner).is_some_and(|id| id != first)
    });
    assert_eq!(terminal_count(&phone), 1);
    assert_eq!(*keyboard_requests.peek(), 0);

    desktop.sync_and_update();
    assert_eq!(terminal_count(&desktop), 2);
    let later = server
        .runtime
        .block_on(connection.workspace_layout())
        .unwrap();
    assert_eq!(later.revision, layout.revision);
    assert_eq!(later.snapshot, layout.snapshot);
    let sessions = server.sessions();
    assert!(sessions.iter().all(|session| session.controller_attached));
    assert_eq!(
        sessions
            .into_iter()
            .map(|session| session.id)
            .collect::<HashSet<_>>(),
        ids
    );
}
