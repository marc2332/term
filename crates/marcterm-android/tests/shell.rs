#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::time::{Duration, Instant};

use freya::prelude::*;
use freya_testing::prelude::*;
use marcterm_android::shell::{AndroidEnvironment, AndroidShell, KeyboardControl};
use marcterm_client::Connection;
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

#[test]
fn routes_keep_the_measured_terminal_attached() {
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
    let id = "android-test-server";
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
        let session = connection
            .create_workspace_session("Android workspace")
            .await
            .unwrap();
        let scoped = connection.for_workspace_session(&session.id).unwrap();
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
    let (mut runner, mut system) = TestingRunner::new(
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
    runner.press_touch(settings_tab);
    runner.poll_n(Duration::from_millis(16), 4);
    assert!(label(&runner, "Plugins").is_none());
    runner.release_touch(settings_tab);
    click(&mut runner, "Plugins");
    wait(&mut runner, |runner| {
        label(runner, "Connect to a session to see its plugins.").is_some()
    });
    click(&mut runner, "Back");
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

    secrets.delete(id).unwrap();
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

    secrets.save(id, &key).unwrap();
    click(&mut runner, "Testing device");
    right_click(&mut runner, "Android workspace");
    wait(&mut runner, |runner| label(runner, "Rename").is_some());
    assert!(terminal(&runner).is_none());
    runner.press_key(Key::Named(NamedKey::Escape));
    click(&mut runner, "Android workspace");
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
    runner.press_touch(point);
    runner.release_touch(point);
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
    runner.press_touch(start);
    runner.move_touch(end);
    runner.release_touch(end);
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
        terminal(runner).is_none() && label(runner, "Plugins").is_some()
    });
    assert!(label(&runner, "Session").is_some());
    assert!(sessions()[0].controller_attached);
    click(&mut runner, "Plugins");
    wait(&mut runner, |runner| {
        label(runner, "This server has no plugins loaded.").is_some()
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

    let project = label(&runner, "Filter project").unwrap();
    runner.press_touch(project);
    wait(&mut runner, |runner| {
        label(runner, "Show all worktrees").is_some()
    });
    runner.release_touch(project);
    click(&mut runner, "Show all worktrees");
    wait(&mut runner, |runner| terminal_rows(runner) == 2);
    let heights = runner.find_many(|node, element| {
        (element.accessibility().builder.role() == AccessibilityRole::Button
            && node.children().iter().any(|child| {
                child.element().accessibility().builder.label() == Some("Open terminal")
            }))
        .then(|| node.layout().area.height())
    });
    assert_eq!(heights, [50., 50.], "worktree and terminal button heights");

    click(&mut runner, "Add Project");
    click(&mut runner, "Back");
    wait(&mut runner, |runner| terminal_rows(runner) == 2);
    right_click(&mut runner, "Filter project");
    click(&mut runner, "Show only active worktrees");
    wait(&mut runner, |runner| terminal_rows(runner) == 1);

    assert!(label(&runner, "Leave session").is_none());
    click(&mut runner, "Session actions");
    click(&mut runner, "Leave session");
    wait(&mut runner, |runner| {
        label(runner, "Android workspace").is_some() && !sessions()[0].controller_attached
    });
    assert_eq!(sessions()[0].id, first.id);
    click(&mut runner, "New session");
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
    let second_panel = label(&runner, "Panel 2").unwrap();
    runner.press_touch(second_panel);
    wait(&mut runner, |runner| label(runner, "Close panel").is_some());
    runner.release_touch(second_panel);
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
    runner.move_cursor(cursor);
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
    runner.click_cursor(label(runner, text).unwrap());
    runner.sync_and_update();
}

#[track_caller]
fn wait(runner: &mut TestingRunner, predicate: impl Fn(&TestingRunner) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        runner.sync_and_update();
        if predicate(runner) {
            return;
        }
        runner.poll_n(Duration::from_millis(10), 1);
    }
    panic!(
        "Timed out waiting for Android shell: {:?}",
        runner.find_many(|_, element| Label::try_downcast(element).map(|label| label.text.clone()))
    );
}
