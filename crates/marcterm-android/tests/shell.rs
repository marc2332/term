#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::Duration;

use freya::prelude::*;
use freya_testing::prelude::*;
use marcterm_android::shell::{AndroidEnvironment, AndroidShell, KeyboardControl};
use marcterm_client::Connection;
use marcterm_protocol::{
    AgentIcon, AgentIconColor, AgentProfileDraft, AgentTarget, LaunchAgentRequest, TabId,
    UpdateAgentProfile, WorkspaceCommand, WorkspaceLayout, WorkspacePanel, WorkspaceTab,
};
use marcterm_secrets::Secrets;
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::Auth;
use marcterm_server::keys::ApiKeys;
use marcterm_ui::DeviceProfile;

const VIEWPORT_WIDTH: f64 = 390.;

#[derive(Clone, Copy)]
struct SystemEvents {
    height: State<f32>,
    keyboard_requests: State<usize>,
}

impl SystemEvents {
    fn get() -> Self {
        consume_context()
    }
}

struct ShellFixture {
    runner: TestingRunner,
    runtime: tokio::runtime::Runtime,
    directory: tempfile::TempDir,
    server: ServerState,
    connection: Connection,
    shell: std::path::PathBuf,
    system: SystemEvents,
    back: async_channel::Sender<()>,
    secrets: Secrets,
    key: String,
}

impl ShellFixture {
    const DEVICE_ID: &str = "android-test-server";

    fn new() -> Self {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let directory = tempfile::tempdir().unwrap();
        let shell = directory.path().join("test-shell");
        std::fs::write(&shell, "#!/bin/sh\nstty size > \"$0.size\"\nprintf '\\033]0;Retained terminal\\007retained-output\\n'\nstty raw -echo\nexec cat > \"$0.input\"\n").unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700)).unwrap();
        let key = ApiKeys::new(directory.path().into())
            .create("Android shell test")
            .unwrap()
            .1;
        let id = Self::DEVICE_ID;
        let server = ServerState::new(Auth::new(directory.path().into()), id.into())
            .with_shell(Some(shell.display().to_string()));
        let (connection, profile_path) = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let application = router(server.clone());
            tokio::spawn(async move {
                axum::serve(listener, application).await.unwrap();
            });
            let connection = Connection::connect(&endpoint, &key, Some(id))
                .await
                .unwrap();
            let scoped = connection;
            let path = directory.path().join("devices.json");
            DeviceProfile::save(
                &path,
                &[DeviceProfile {
                    id: id.into(),
                    name: "Testing device".into(),
                    endpoint: endpoint.clone(),
                }],
            )
            .await
            .unwrap();
            (scoped, path)
        });
        let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
        secrets.save(id, &key).unwrap();
        let app_secrets = secrets.clone();
        let (back, back_requests) = async_channel::unbounded();
        let (runner, system) = TestingRunner::new(
            move || {
                let system = use_hook(SystemEvents::get);
                AndroidShell {
                    profile_path: profile_path.clone(),
                    environment: AndroidEnvironment {
                        keyboard_height: system.height.into_readable(),
                        safe_area: Gaps::new(0., 0., 24., 0.).into(),
                        back_requests: Some(back_requests.clone()),
                    },
                }
            },
            (VIEWPORT_WIDTH as f32, 840.).into(),
            move |runner| {
                runner.provide_root_context(|| app_secrets);
                let system = runner.provide_root_context(|| SystemEvents {
                    height: State::create(0.),
                    keyboard_requests: State::create(0),
                });
                let mut requests = system.keyboard_requests;
                runner.provide_root_context(move || {
                    KeyboardControl(
                        (move |()| {
                            let next = *requests.peek() + 1;
                            requests.set(next);
                        })
                        .into(),
                    )
                });
                system
            },
            1.,
        );
        drop(_guard);
        Self {
            runner,
            runtime,
            directory,
            server,
            connection,
            shell,
            system,
            back,
            secrets,
            key,
        }
    }
}

#[test]
fn routes_keep_the_measured_terminal_attached() {
    let ShellFixture {
        mut runner,
        runtime,
        directory: _directory,
        server,
        connection,
        shell,
        mut system,
        back,
        secrets,
        key,
    } = ShellFixture::new();
    let _guard = runtime.enter();
    let sessions = || {
        runtime.block_on(async {
            server
                .sessions
                .lock()
                .await
                .values()
                .map(|session| session.info().unwrap())
                .collect::<Vec<_>>()
        })
    };

    wait(&mut runner, |runner| label(runner, "Devices").is_some());
    let settings_tab = label(&runner, "Settings").unwrap();
    runner.press_touch_at(settings_tab);
    runner.poll_n(Duration::from_millis(16), 4);
    assert!(label(&runner, "Metrics").is_none());
    runner.release_touch_at(settings_tab);
    wait(&mut runner, |runner| label(runner, "Metrics").is_some());
    assert!(label(&runner, "Back").is_none());
    click(&mut runner, "Metrics");
    wait(&mut runner, |runner| {
        label(runner, "Metrics overlays are unavailable.").is_some()
    });
    back.try_send(()).unwrap();
    click(&mut runner, "About");
    let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
    wait(&mut runner, |runner| label(runner, &version).is_some());
    click(&mut runner, "Back");
    click(&mut runner, "Devices");
    wait(&mut runner, |runner| {
        label(runner, "Testing device").is_some() && label(runner, "Connected").is_some()
    });
    right_click(&mut runner, "Testing device");
    wait(&mut runner, |runner| label(runner, "Edit device").is_some());
    assert!(label(&runner, "Options").is_none());
    runner.press_key(Key::Named(NamedKey::Escape));
    right_click(&mut runner, "Testing device");
    click(&mut runner, "Disconnect");
    wait(&mut runner, |runner| {
        label(runner, "Disconnected").is_some()
    });

    secrets.delete(ShellFixture::DEVICE_ID).unwrap();
    click(&mut runner, "Testing device");
    wait(&mut runner, |runner| label(runner, "Cancel").is_some());
    back.try_send(()).unwrap();
    wait(&mut runner, |runner| {
        label(runner, "Your devices").is_some()
    });
    assert!(label(&runner, "Sessions").is_none());

    click(&mut runner, "Add a device");
    wait(&mut runner, |runner| label(runner, "Add device").is_some());
    click(&mut runner, "Cancel");
    wait(&mut runner, |runner| {
        label(runner, "Your devices").is_some()
    });

    secrets.save(ShellFixture::DEVICE_ID, &key).unwrap();
    click(&mut runner, "Testing device");
    click(&mut runner, "Add Project");
    click(&mut runner, "Back");
    wait(&mut runner, |runner| {
        label(runner, "New Terminal").is_some()
    });
    assert!(terminal(&runner).is_none());
    click(&mut runner, "New Terminal");
    wait(&mut runner, |runner| {
        terminal(runner).is_some()
            && sessions()
                .first()
                .is_some_and(|session| session.controller_attached)
            && shell.with_extension("size").exists()
            && label(runner, "Connecting to server…").is_none()
    });
    let first = sessions().pop().unwrap();
    let initial_size = std::fs::read_to_string(shell.with_extension("size")).unwrap();
    assert_eq!(
        initial_size.trim(),
        format!("{} {}", first.rows, first.columns)
    );
    assert_ne!((first.rows, first.columns), (24, 80));
    wait(&mut runner, |_| {
        runtime
            .block_on(connection.workspace_layout())
            .unwrap()
            .snapshot
            .is_some()
    });
    let terminal_id = terminal(&runner).unwrap().1;
    assert_eq!(*system.keyboard_requests.peek(), 0);

    let point = terminal(&runner).unwrap().0.center().to_f64();
    runner.press_touch_at(point);
    runner.release_touch_at(point);
    runner.sync_and_update();
    assert_eq!(*system.keyboard_requests.peek(), 1);
    wait(&mut runner, |runner| {
        terminal(runner).is_some_and(|(area, _)| area.min_x() == 0.)
    });
    runner.run_in(|| system.height.set(230.));
    runner.sync_and_update();
    assert_eq!(
        terminal(&runner).unwrap().0.min_x(),
        0.,
        "showing the keyboard must not restart the page slide"
    );
    wait(&mut runner, |runner| {
        label(runner, "Session").is_none() && sessions()[0].rows < first.rows
    });
    assert!(label(&runner, "Esc").is_some());
    runner.run_in(|| system.height.set(0.));
    runner.sync_and_update();
    assert_eq!(
        terminal(&runner).unwrap().0.min_x(),
        0.,
        "hiding the keyboard must not restart the page slide"
    );
    wait(&mut runner, |_| sessions()[0].rows == first.rows);
    assert!(label(&runner, "Settings").is_none());

    back.try_send(()).unwrap();
    wait(&mut runner, |runner| {
        label(runner, "New Terminal").is_some() && label(runner, "Retained terminal").is_some()
    });
    assert!(terminal(&runner).is_none());
    assert_eq!(sessions()[0].id, first.id);
    assert!(sessions()[0].controller_attached);

    runner.run_in(|| system.height.set(650.));
    wait(&mut runner, |runner| {
        label(runner, "Projects").is_some() && !has_label(runner, "Retained terminal")
    });
    let start = label(&runner, "Projects").unwrap();
    let end = (start.x, start.y - 60.);
    runner.press_touch_at(start);
    runner.move_touch_to(end);
    runner.release_touch_at(end);
    wait(&mut runner, |runner| {
        label(runner, "Retained terminal").is_some()
    });
    runner.run_in(|| system.height.set(0.));
    wait(&mut runner, |runner| {
        label(runner, "Retained terminal").is_some_and(|point| point.y > 190.)
    });

    click(&mut runner, "Retained terminal");
    wait(&mut runner, |runner| terminal(runner).is_some());
    assert_eq!(terminal(&runner).unwrap().1, terminal_id);
    click(&mut runner, "Back");
    click(&mut runner, "Settings");
    wait(&mut runner, |runner| {
        terminal(runner).is_none() && label(runner, "Metrics").is_some()
    });
    assert!(label(&runner, "Session").is_some());
    assert!(sessions()[0].controller_attached);
    click(&mut runner, "Metrics");
    wait(&mut runner, |runner| {
        label(runner, "Metrics overlays are unavailable.").is_some()
    });
    back.try_send(()).unwrap();
    back.try_send(()).unwrap();
    click(&mut runner, "Retained terminal");
    wait(&mut runner, |runner| terminal(runner).is_some());
    assert_eq!(terminal(&runner).unwrap().1, terminal_id);
    assert_eq!(*system.keyboard_requests.peek(), 1);
    assert_eq!(sessions().len(), 1);
    assert_eq!(sessions()[0].id, first.id);
    assert!(sessions()[0].controller_attached);
    assert!(
        std::fs::read(shell.with_extension("input"))
            .unwrap()
            .is_empty(),
        "Back must not send Esc or any other bytes to the shell"
    );
    click(&mut runner, "Ctrl-C");
    wait(&mut runner, |_| {
        std::fs::read(shell.with_extension("input")).is_ok_and(|bytes| bytes == [3])
    });
    click(&mut runner, "Back");
    assert!(label(&runner, "Back to devices").is_none());
    click(&mut runner, "Session actions");
    click(&mut runner, "Back to devices");
    wait(&mut runner, |runner| {
        label(runner, "Your devices").is_some()
    });
    assert_eq!(sessions()[0].id, first.id);
    drop(runner);
    runtime.block_on(server.shutdown());
}

#[test]
fn worktree_filter_survives_add_project_navigation() {
    let ShellFixture {
        mut runner,
        runtime,
        directory,
        server,
        ..
    } = ShellFixture::new();
    let _guard = runtime.enter();
    click(&mut runner, "Testing device");
    click(&mut runner, "New Terminal");
    wait(&mut runner, |runner| terminal(runner).is_some());
    click(&mut runner, "Back");
    let repository = directory.path().join("Filter project");
    assert!(
        Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&repository)
            .status()
            .unwrap()
            .success()
    );
    click(&mut runner, "Add Project");
    click(&mut runner, "Path to git repository");
    runner.write_text(repository.display());
    click(&mut runner, "Add");
    wait(&mut runner, |runner| {
        label(runner, "Filter project").is_some()
    });
    assert_eq!(
        terminal_rows(&runner),
        1,
        "sleeping worktrees are hidden by default"
    );

    right_click(&mut runner, "Filter project");
    click(&mut runner, "Show all worktrees");
    wait(&mut runner, |runner| terminal_rows(runner) == 2);

    click(&mut runner, "Add Project");
    click(&mut runner, "Back");
    wait(&mut runner, |runner| terminal_rows(runner) == 2);
    right_click(&mut runner, "Filter project");
    click(&mut runner, "Show only active worktrees");
    wait(&mut runner, |runner| terminal_rows(runner) == 1);

    drop(runner);
    runtime.block_on(server.shutdown());
}

#[test]
fn closing_an_inactive_split_preserves_the_focused_panel() {
    let ShellFixture {
        mut runner,
        runtime,
        directory: _directory,
        server,
        back,
        ..
    } = ShellFixture::new();
    let _guard = runtime.enter();
    click(&mut runner, "Testing device");
    click(&mut runner, "New Terminal");
    wait(&mut runner, |runner| {
        terminal(runner).is_some() && label(runner, "Connecting to server…").is_none()
    });
    let original_panel = terminal(&runner).unwrap().1;
    click(&mut runner, "Split");
    wait(&mut runner, |runner| {
        label(runner, "Panel 2").is_some()
            && terminal(runner).is_some_and(|(_, id)| id != original_panel)
            && label(runner, "Connecting to server…").is_none()
    });
    click(&mut runner, "Panel 1");
    wait(&mut runner, |runner| {
        terminal(runner).is_some_and(|(_, id)| id == original_panel)
    });
    right_click(&mut runner, "Panel 2");
    wait(&mut runner, |runner| label(runner, "Close panel").is_some());
    assert_eq!(terminal(&runner).unwrap().1, original_panel);
    click(&mut runner, "Close panel");
    wait(&mut runner, |runner| label(runner, "Panel 2").is_none());
    assert_eq!(terminal(&runner).unwrap().1, original_panel);
    back.try_send(()).unwrap();
    wait(&mut runner, |runner| {
        label(runner, "New Terminal").is_some()
    });
    assert!(terminal(&runner).is_none());
    drop(runner);
    runtime.block_on(server.shutdown());
}

#[test]
fn workspace_shows_both_worktree_agents() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let directory = tempfile::tempdir().unwrap();
    let repository = directory.path().join("Bot project");
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .arg(&repository)
            .status()
            .unwrap()
            .success()
    );
    let key = ApiKeys::new(directory.path().into())
        .create("Android bot test")
        .unwrap()
        .1;
    let id = "android-bot-test-server";
    let server = ServerState::new(Auth::new(directory.path().into()), id.into());
    let (connection, profile_path, tab_id, bots, shell_id) = runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let application = router(server.clone());
        tokio::spawn(async move { axum::serve(listener, application).await.unwrap() });
        let connection = Connection::connect(&endpoint, &key, Some(id))
            .await
            .unwrap();
        let scoped = connection;
        let shell = scoped
            .create_session(Some(repository.to_string_lossy().into_owned()))
            .await
            .unwrap();
        let tab_id = TabId::new();
        scoped
            .control()
            .await
            .send_workspace_command(WorkspaceCommand::OpenTab {
                project: Some(repository.clone()),
                tab: WorkspaceTab {
                    id: tab_id,
                    worktree: Some(repository.clone()),
                    custom_title: None,
                    group: None,
                    layout: WorkspacePanel::Leaf {
                        cwd: Some(repository.clone()),
                        session_id: shell.id.clone(),
                        agent: None,
                    },
                    active_leaf: 0,
                },
            })
            .await
            .unwrap();
        let mut bots = Vec::new();
        for (name, standalone, icon) in [
            ("Builder", false, AgentIcon::Claude),
            ("Reviewer", false, AgentIcon::OpenCode),
            ("Scout", true, AgentIcon::Robot),
        ] {
            let profile = scoped
                .create_agent_profile(&AgentProfileDraft {
                    name: name.into(),
                    icon: Some(icon),
                    icon_color: standalone.then_some(AgentIconColor::Mint),
                    executable: "/bin/sh".into(),
                    args: Vec::new(),
                })
                .await
                .unwrap();
            let document = scoped
                .launch_agent(&LaunchAgentRequest {
                    target: if standalone {
                        AgentTarget::Standalone
                    } else {
                        AgentTarget::WorktreeSplit {
                            project: repository.clone(),
                            worktree: repository.clone(),
                            target_session_id: shell.id.clone(),
                            vertical: false,
                        }
                    },
                    panel_id: TabId::new(),
                    profile_id: profile.id,
                })
                .await
                .unwrap();
            let workspace: WorkspaceLayout =
                serde_json::from_value(document.snapshot.unwrap()).unwrap();
            let terminal = workspace
                .session_ids()
                .into_iter()
                .find(|terminal| terminal != &shell.id && !bots.contains(terminal))
                .unwrap();
            bots.push(terminal);
            if standalone {
                let updated = scoped
                    .update_agent_profile(
                        profile.id,
                        &UpdateAgentProfile {
                            revision: profile.revision,
                            draft: AgentProfileDraft {
                                icon: Some(AgentIcon::Pi),
                                ..profile.draft
                            },
                        },
                    )
                    .await
                    .unwrap();
                assert_eq!(updated.draft.icon_color, None);
            }
        }
        let path = directory.path().join("devices.json");
        DeviceProfile::save(
            &path,
            &[DeviceProfile {
                id: id.into(),
                name: "Bot test device".into(),
                endpoint,
            }],
        )
        .await
        .unwrap();
        (scoped, path, tab_id, bots, shell.id)
    });
    let owners = runtime.block_on(async {
        let sessions = server.sessions.lock().await;
        bots.iter()
            .map(|id| sessions[id].take_control().unwrap())
            .collect::<Vec<_>>()
    });
    let secrets = Secrets::with_store(keyring_core::mock::Store::new().unwrap());
    secrets.save(id, &key).unwrap();
    let (mut runner, _) = TestingRunner::new(
        move || AndroidShell {
            profile_path: profile_path.clone(),
            environment: AndroidEnvironment {
                keyboard_height: 0_f32.into(),
                safe_area: Gaps::new(0., 0., 24., 0.).into(),
                back_requests: None,
            },
        },
        (VIEWPORT_WIDTH as f32, 840.).into(),
        move |runner| {
            runner.provide_root_context(|| secrets);
        },
        1.,
    );
    wait(&mut runner, |runner| {
        label(runner, "Bot test device").is_some()
    });
    click(&mut runner, "Bot test device");
    wait(&mut runner, |runner| {
        label(runner, "Builder").is_some() && label(runner, "Reviewer").is_some()
    });
    wait(&mut runner, |runner| label(runner, "Pi Agent").is_some());
    let standalone_icons = runner.find_many(|node, element| {
        (element.accessibility().builder.label() == Some("Pi Agent") && node.is_visible())
            .then_some(())
    });
    assert_eq!(standalone_icons.len(), 2);
    assert!(label(&runner, "Robot").is_none());
    assert!(label(&runner, "Claude Code").is_some());
    assert!(label(&runner, "OpenCode").is_some());
    assert!(label(&runner, "Git worktree").is_some());
    let standalone_rows = runner.find_many(|node, element| {
        Label::try_downcast(element)
            .filter(|label| label.text == "Scout")
            .map(|_| node.layout().area.center().to_f64())
    });
    assert!(label(&runner, "Bots").is_some());
    assert_eq!(standalone_rows.len(), 2);
    let standalone = standalone_rows
        .into_iter()
        .max_by(|first, second| first.y.total_cmp(&second.y))
        .unwrap();
    runner.click_at(standalone);
    wait(&mut runner, |runner| {
        label(runner, "Take control").is_some()
    });
    assert!(owners[2].is_active());
    click(&mut runner, "Back");
    click(&mut runner, "Builder");
    wait(&mut runner, |runner| {
        label(runner, "Take control").is_some()
    });
    let builder = terminal(&runner).unwrap().1;
    assert!(owners[0].is_active());
    assert!(label(&runner, "Split").is_none());
    click(&mut runner, "Back");
    click(&mut runner, "Reviewer");
    wait(&mut runner, |runner| {
        label(runner, "Take control").is_some()
    });
    assert_ne!(terminal(&runner).unwrap().1, builder);
    assert!(owners[1].is_active());
    click(&mut runner, "Take control");
    wait(&mut runner, |runner| {
        !owners[1].is_active() && label(runner, "Take control").is_none()
    });
    assert!(owners[0].is_active());
    runtime.block_on(async {
        let sessions = server.sessions.lock().await;
        assert_eq!(sessions.len(), 4);
        assert!(sessions.contains_key(&shell_id));
        assert!(bots.iter().all(|id| sessions.contains_key(id)));
    });

    runtime.block_on(async {
        connection
            .control()
            .await
            .send_workspace_command(WorkspaceCommand::ClosePanel {
                tab_id,
                session_id: bots[1].clone(),
            })
            .await
            .unwrap();
    });
    wait(&mut runner, |runner| {
        label(runner, "Bot panel is no longer open").is_some() && terminal(runner).is_none()
    });
    drop(runner);
    runtime.block_on(server.shutdown());
}

fn terminal(runner: &TestingRunner) -> Option<(Area, AccessibilityId)> {
    runner.find(|node, element| {
        (element.accessibility().builder.role() == AccessibilityRole::Terminal)
            .then(|| (node.layout().area, element.accessibility().a11y_id.unwrap()))
    })
}

fn terminal_rows(runner: &TestingRunner) -> usize {
    runner
        .find_many(|_, element| {
            (element.accessibility().builder.label() == Some("Open terminal")).then_some(())
        })
        .len()
}

fn has_label(runner: &TestingRunner, text: &str) -> bool {
    runner
        .find(|_, element| {
            Label::try_downcast(element)
                .filter(|label| label.text == text)
                .map(|_| ())
        })
        .is_some()
}

fn label(runner: &TestingRunner, text: &str) -> Option<CursorPoint> {
    runner.find(|node, element| {
        ((Label::try_downcast(element).is_some_and(|label| label.text == text)
            || element.accessibility().builder.label() == Some(text))
            && node.is_visible())
        .then(|| node.layout().area.center().to_f64())
    })
}

#[track_caller]
fn right_click(runner: &mut TestingRunner, text: &str) {
    wait(runner, |runner| label(runner, text).is_some());
    let cursor = label(runner, text).unwrap();
    runner.move_cursor_to(cursor);
    for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
        runner.send_event(PlatformEvent::Mouse {
            name,
            cursor,
            button: Some(MouseButton::Right),
        });
        runner.sync_and_update();
    }
}

#[track_caller]
fn click(runner: &mut TestingRunner, text: &str) {
    wait(runner, |runner| {
        label(runner, text).is_some_and(|point| (0. ..VIEWPORT_WIDTH).contains(&point.x))
    });
    runner.click_at(label(runner, text).unwrap());
    runner.sync_and_update();
}

#[track_caller]
fn wait(runner: &mut TestingRunner, predicate: impl Fn(&TestingRunner) -> bool) {
    runner.wait_until(Duration::from_secs(8), predicate);
}
