use std::any::Any;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use axum::Json;
use axum::routing::post;
use freya::elements::image::ImageElement;
use freya::prelude::*;
use freya::terminal::Terminal;
use freya_testing::prelude::*;
use futures::executor::block_on;
use marcterm_client::Connection;
use marcterm_desktop::shell::DesktopShell;
use marcterm_projects::{DiffStats, ProjectInfo, PullRequestInfo, PullRequestStatus, Worktree};
use marcterm_protocol::{
    AgentIcon, AgentIconColor, AgentPanel, AgentProfileDraft, AgentRole, AgentTarget,
    LaunchAgentRequest, TabId, WorkspaceCommand, WorkspacePanel, WorkspaceTab,
};
use marcterm_secrets::Secrets;
use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::keys::ApiKeys;
use marcterm_ui::DeviceProfile;

struct ArchiveFixture {
    runtime: tokio::runtime::Runtime,
    state: ServerState,
    task: tokio::task::JoinHandle<()>,
    directory: tempfile::TempDir,
    profile_path: PathBuf,
    endpoint: String,
    api_key: String,
}

impl ArchiveFixture {
    fn git(directory: &Path, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(directory)
            .args(arguments)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let project = ProjectInfo {
            root: directory.path().join("project"),
            main: directory.path().join("project/trunk"),
            name: "project".into(),
        };
        std::fs::create_dir_all(&project.main).unwrap();
        Self::git(&project.main, &["init", "-q", "-b", "main"]);
        Self::git(&project.main, &["config", "user.name", "Test User"]);
        Self::git(
            &project.main,
            &["config", "user.email", "test@example.invalid"],
        );
        Self::git(
            &project.main,
            &[
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--allow-empty",
                "-m",
                "initial",
            ],
        );
        let mut worktrees = Vec::new();
        for (name, weeks) in [
            ("main", 20),
            ("existing", 20),
            ("merged", 20),
            ("three", 3),
            ("six", 6),
            ("ten", 10),
            ("seventeen", 17),
            ("recent", 1),
            ("closed", 1),
            ("unknown", 0),
        ] {
            let path = if name == "main" {
                project.main.clone()
            } else {
                project.root.join(name)
            };
            let mut worktree = Worktree::placeholder(path);
            worktree.name = name.to_owned();
            if name != "main" {
                Self::git(
                    &project.main,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        "-b",
                        name,
                        worktree.path.to_str().unwrap(),
                    ],
                );
            }
            worktree.branch = Some(name.to_string());
            worktree.is_main = name == "main";
            worktree.diff = match name {
                "three" => Some(DiffStats {
                    added: 1,
                    removed: 0,
                }),
                "six" => None,
                _ => Some(DiffStats::default()),
            };
            worktree.last_commit = (weeks > 0)
                .then(|| SystemTime::now() - Duration::from_secs(weeks * 7 * 24 * 60 * 60));
            worktree.pull_request = Some(PullRequestInfo {
                number: 1,
                status: if matches!(name, "main" | "existing" | "merged") {
                    PullRequestStatus::Merged
                } else if name == "closed" {
                    PullRequestStatus::Closed
                } else {
                    PullRequestStatus::Open
                },
                url: String::new(),
            });
            if name == "three" {
                std::fs::write(worktree.path.join("unfinished.txt"), "keep this work").unwrap();
            }
            worktrees.push(worktree);
        }
        let (_, api_key) = ApiKeys::new(directory.path().to_path_buf())
            .create("Archive test")
            .unwrap();
        let server_id = random_id();
        let state = ServerState::new(Auth::new(directory.path().to_path_buf()), server_id.clone());
        let runtime = tokio::runtime::Runtime::new().unwrap();

        let application = axum::Router::new()
            .route(
                "/api/projects/detect",
                post(move || {
                    let project = project.clone();
                    async move { Json(project) }
                }),
            )
            .route(
                "/api/projects/worktrees",
                post(move || {
                    let worktrees: Vec<_> = worktrees
                        .iter()
                        .filter(|worktree| worktree.path.exists())
                        .cloned()
                        .collect();
                    async move { Json(worktrees) }
                }),
            )
            .fallback_service(router(state.clone()));
        let (endpoint, task) = runtime.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let task = tokio::spawn(async move {
                axum::serve(listener, application).await.unwrap();
            });
            (endpoint, task)
        });
        let profile_path = directory.path().join("devices.json");
        block_on(DeviceProfile::save(
            &profile_path,
            &[DeviceProfile {
                id: server_id,
                name: "Archive server".into(),
                endpoint: endpoint.clone(),
            }],
        ))
        .unwrap();
        Self {
            runtime,
            state,
            task,
            directory,
            profile_path,
            endpoint,
            api_key,
        }
    }

    fn launch(&self) -> Sidebar {
        self.launch_at_height(900.)
    }

    fn launch_at_height(&self, height: f32) -> Sidebar {
        let mut sidebar = self.launch_with_defaults(height);
        sidebar.project_action("Show all worktrees");
        sidebar.wait_for(|sidebar| sidebar.paragraph_exists("three"));
        sidebar
    }

    fn launch_with_defaults(&self, height: f32) -> Sidebar {
        let path = self.profile_path.clone();
        let mut sidebar = Sidebar(
            TestingRunner::new(
                move || DesktopShell {
                    profile_path: path.clone(),
                },
                (1100., height).into(),
                |runner| {
                    runner.provide_root_context(|| {
                        Secrets::with_store(keyring_core::mock::Store::new().unwrap())
                    });
                },
                1.,
            )
            .0,
        );
        sidebar.wait_for(|sidebar| sidebar.label_exists("Archive server"));
        sidebar.click_label("Archive server");
        sidebar.wait_for(|sidebar| sidebar.paragraph_exists("16-character API key"));
        sidebar.fill_input("16-character API key", &self.api_key);
        sidebar.click_label("Connect");
        sidebar.wait_for(|sidebar| sidebar.action_exists("Add project"));
        sidebar.0.poll_n(Duration::from_millis(16), 20);
        if !sidebar.label_exists("project") {
            sidebar.click_action("Add project");
            sidebar.wait_for(|sidebar| sidebar.paragraph_exists("~/Projects/myproject"));
            sidebar.fill_input(
                "~/Projects/myproject",
                &self.directory.path().join("project").display().to_string(),
            );
            sidebar.click_label("Add");
        }
        sidebar.wait_for(|sidebar| sidebar.label_exists("project"));
        sidebar
    }

    fn groups(&self) -> serde_json::Value {
        std::fs::read(
            self.directory
                .path()
                .join("host-workspace/project-prefs.json"),
        )
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|entries| entries.get(0)?.get("groups").cloned())
        .unwrap_or_else(|| serde_json::json!([]))
    }

    fn archived(&self) -> Vec<String> {
        [
            "existing",
            "merged",
            "three",
            "six",
            "ten",
            "seventeen",
            "recent",
            "closed",
            "unknown",
        ]
        .into_iter()
        .filter(|name| !self.directory.path().join("project").join(name).exists())
        .map(str::to_string)
        .collect()
    }
}

impl Drop for ArchiveFixture {
    fn drop(&mut self) {
        self.runtime.block_on(self.state.shutdown());
        self.task.abort();
    }
}

struct Sidebar(TestingRunner);

impl Sidebar {
    fn label_point(&self, text: &str) -> CursorPoint {
        self.label_area(text).center().to_f64()
    }

    fn label_area(&self, text: &str) -> Area {
        self.0
            .find(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == text)
                    .map(|_| node.layout().area)
            })
            .unwrap_or_else(|| panic!("Missing label: {text}"))
    }

    fn worktree_point(&self, text: &str) -> CursorPoint {
        self.worktree_area(text).center().to_f64()
    }

    fn worktree_area(&self, text: &str) -> Area {
        self.0
            .find(|node, element| {
                Paragraph::try_downcast(element)
                    .filter(|paragraph| {
                        node.is_visible()
                            && paragraph
                                .spans
                                .iter()
                                .map(|span| span.text.as_ref())
                                .collect::<String>()
                                == text
                    })
                    .map(|_| node.layout().area)
            })
            .unwrap_or_else(|| panic!("Missing worktree: {text}"))
    }

    fn drag_worktree(&mut self, source: &str, target: &str) {
        self.0.poll_n(Duration::from_millis(16), 40);
        let source = self.worktree_point(source);
        let target = self.worktree_point(target);
        self.0.press_at(source);
        self.0.move_cursor_to(target);
        self.0.release_at(target);
        self.0.sync_and_update();
    }

    fn label_exists(&self, text: &str) -> bool {
        self.0
            .find(|_, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == text)
                    .map(|_| ())
            })
            .is_some()
    }

    fn paragraph_exists(&self, text: &str) -> bool {
        self.0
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

    fn click_label(&mut self, text: &str) {
        let point = self.label_point(text);
        self.0.click_at(point);
        self.0.sync_and_update();
    }

    fn action_area(&self, name: &str) -> Area {
        self.0
            .find(|node, element| {
                (element.accessibility().builder.label() == Some(name) && node.is_visible())
                    .then(|| node.layout().area)
            })
            .unwrap_or_else(|| panic!("Missing action: {name}"))
    }

    fn action_exists(&self, name: &str) -> bool {
        self.0
            .find(|node, element| {
                (element.accessibility().builder.label() == Some(name) && node.is_visible())
                    .then_some(())
            })
            .is_some()
    }

    fn project_action(&mut self, name: &str) {
        self.0.poll_n(Duration::from_millis(16), 20);
        self.hover_label("project");
        let point = self.action_area(name).center().to_f64();
        self.0.click_at(point);
        self.0.sync_and_update();
        self.0.poll_n(Duration::from_millis(16), 20);
    }

    fn click_action(&mut self, name: &str) {
        let point = self.action_area(name).center().to_f64();
        self.0.move_cursor_to(point);
        self.0.sync_and_update();
        self.0.click_at(point);
        self.0.sync_and_update();
    }

    fn hover_label(&mut self, text: &str) {
        let point = self.label_point(text);
        self.0.move_cursor_to(point);
        self.0.sync_and_update();
    }

    fn fill_input(&mut self, placeholder: &str, text: &str) {
        let point = self
            .0
            .find(|node, element| {
                Paragraph::try_downcast(element)
                    .filter(|paragraph| paragraph.spans.iter().any(|span| span.text == placeholder))
                    .map(|_| node.layout().area.center().to_f64())
            })
            .unwrap_or_else(|| panic!("Missing input: {placeholder}"));
        self.0.click_at(point);
        self.0.write_text(text);
        self.0.sync_and_update();
    }

    fn open_project_menu(&mut self) {
        self.0.poll_n(Duration::from_millis(20), 20);
        self.open_menu(self.label_point("project"));
    }

    fn open_menu(&mut self, cursor: CursorPoint) {
        for name in [MouseEventName::MouseDown, MouseEventName::MouseUp] {
            self.0.send_event(PlatformEvent::Mouse {
                name,
                cursor,
                button: Some(MouseButton::Right),
            });
            self.0.sync_and_update();
        }
    }

    fn replace_text(&mut self, text: &str) {
        self.0.send_event(PlatformEvent::Keyboard {
            name: KeyboardEventName::KeyDown,
            key: Key::Character("a".into()),
            code: Code::Unidentified,
            modifiers: if cfg!(target_os = "macos") {
                Modifiers::META
            } else {
                Modifiers::CONTROL
            },
        });
        self.0.sync_and_update();
        self.0.write_text(text);
        self.0.sync_and_update();
    }

    #[track_caller]
    fn wait_for(&mut self, predicate: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            self.0.sync_and_update();
            if predicate(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "Timed out waiting for sidebar: {:?}",
                self.0.find_many(|_, element| {
                    element
                        .accessibility()
                        .builder
                        .label()
                        .map(str::to_owned)
                        .or_else(|| {
                            Label::try_downcast(element).map(|label| label.text.to_string())
                        })
                })
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
#[cfg(unix)]
fn worktree_agent_standalone_run_can_be_reselected_and_closed_from_sidebar() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    fixture.runtime.block_on(async {
        let connection = Connection::connect(&fixture.endpoint, &fixture.api_key, None)
            .await
            .unwrap();
        connection
            .create_agent_profile(&AgentProfileDraft {
                name: "Reviewer".into(),
                icon: Some(AgentIcon::Shield),
                icon_color: None,
                executable: "/bin/sh".into(),
                args: vec![],
            })
            .await
            .unwrap();
    });
    let mut sidebar = fixture.launch();
    sidebar.wait_for(|sidebar| sidebar.label_exists("Reviewer"));
    sidebar.0.poll_n(Duration::from_millis(16), 5);
    sidebar.hover_label("project");
    assert!(!sidebar.action_exists("Run bot"));
    sidebar.hover_label("Reviewer");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Run bot"));
    let run = "Bot session: Reviewer";
    assert_eq!(
        sidebar.label_area("Reviewer").min_x(),
        sidebar.worktree_area("three").min_x()
    );
    assert!(!sidebar.label_exists("Remove bot"));
    sidebar.click_action("Run bot");
    sidebar.wait_for(|sidebar| sidebar.action_exists(run));
    let (terminal_count, terminal_id) = fixture.runtime.block_on(async {
        let sessions = fixture.state.sessions.lock().await;
        let run = sessions
            .values()
            .find(|session| {
                session
                    .info()
                    .unwrap()
                    .cwd
                    .components()
                    .any(|part| part.as_os_str() == "bot-runs")
            })
            .unwrap();
        (sessions.len(), run.id.clone())
    });
    let profile = sidebar.label_area("Reviewer");
    let run_title = sidebar
        .0
        .find(|node, element| {
            Label::try_downcast(element)
                .filter(|label| {
                    label.text == "Reviewer" && node.layout().area.min_y() > profile.min_y()
                })
                .map(|_| node.layout().area)
        })
        .expect("Standalone row named Reviewer");
    let run_label_offset = run_title.min_x() - profile.min_x();
    assert!(
        run_label_offset >= 8.,
        "Run row reserves space for the branch guide"
    );
    let run_has_icon = |sidebar: &Sidebar, name| {
        let area = sidebar.action_area(run);
        sidebar
            .0
            .find(|node, element| {
                if element.accessibility().builder.label() != Some(name) {
                    return None;
                }
                let icon = node.layout().area.center();
                (icon.y > area.min_y() && icon.y < area.max_y() && icon.x < run_title.min_x())
                    .then_some(())
            })
            .is_some()
    };
    assert!(run_has_icon(&sidebar, "Shield"));
    assert!(!sidebar.label_exists("Close"));
    sidebar.click_label("Reviewer");
    assert!(sidebar.action_exists(run));
    sidebar.click_label("Bots");
    sidebar.wait_for(|sidebar| !sidebar.label_exists("Reviewer") && !sidebar.action_exists(run));
    sidebar.hover_label("Bots");
    assert!(sidebar.action_exists("Add bot"));
    sidebar.click_label("Bots");
    sidebar.wait_for(|sidebar| sidebar.action_exists(run));
    sidebar.click_action(run);
    sidebar.open_menu(sidebar.label_point("Reviewer"));
    sidebar.click_label("Edit bot");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Edit Bot"));
    sidebar.click_action("Claude Code");
    sidebar.click_label("Save");
    sidebar.wait_for(|sidebar| {
        !sidebar.label_exists("Edit Bot") && run_has_icon(sidebar, "Claude Code")
    });
    assert!(!run_has_icon(&sidebar, "Shield"));
    fixture.runtime.block_on(async {
        let sessions = fixture.state.sessions.lock().await;
        assert_eq!(sessions.len(), terminal_count);
        assert!(sessions.contains_key(&terminal_id));
    });
    sidebar.open_menu(sidebar.label_point("Reviewer"));
    sidebar.click_label("Remove bot");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Remove bot · Archive server"));
    sidebar.click_label("Remove");
    sidebar.wait_for(|sidebar| {
        !sidebar.label_exists("Remove bot · Archive server") && sidebar.action_exists(run)
    });
    sidebar.hover_label("Reviewer");
    sidebar.wait_for(|sidebar| !sidebar.action_exists("Run bot"));
    assert!(fixture.runtime.block_on(async {
        fixture
            .state
            .sessions
            .lock()
            .await
            .contains_key(&terminal_id)
    }));
    sidebar.open_menu(sidebar.action_area(run).center().to_f64());
    sidebar.click_label("Close");
    sidebar.wait_for(|sidebar| !sidebar.action_exists(run));
}

#[test]
#[cfg(unix)]
fn worktree_agent_checkout_moves_the_same_live_panel_without_confirmation() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let connection = fixture.runtime.block_on(async {
        let connection = Connection::connect(&fixture.endpoint, &fixture.api_key, None)
            .await
            .unwrap();
        connection
            .create_agent_profile(&AgentProfileDraft {
                name: "Scout".into(),
                icon: None,
                icon_color: None,
                executable: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "printf '%s' \"$MARCTERM_CHECKOUT_SOCKET\" > socket-ref\nexec /bin/sh".into(),
                ],
            })
            .await
            .unwrap();
        connection
    });
    let mut sidebar = fixture.launch();
    sidebar.wait_for(|sidebar| sidebar.label_exists("Scout"));
    sidebar.0.poll_n(Duration::from_millis(16), 5);
    sidebar.hover_label("Scout");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Run bot"));
    sidebar.click_action("Run bot");
    let terminal_with_socket = || {
        fixture.runtime.block_on(async {
            fixture
                .state
                .sessions
                .lock()
                .await
                .values()
                .find_map(|terminal| {
                    let location = terminal.info().ok()?.cwd.join("socket-ref");
                    let socket = std::fs::read_to_string(location).ok()?;
                    (!socket.is_empty()).then(|| (terminal.clone(), socket))
                })
        })
    };
    sidebar.wait_for(|_| terminal_with_socket().is_some());
    let (terminal, socket) = terminal_with_socket().unwrap();
    let worktree = fixture.directory.path().join("project/three");
    let scoped = fixture.runtime.block_on(async { connection });
    let snapshot = || {
        fixture
            .runtime
            .block_on(async { scoped.workspace_layout().await.unwrap().snapshot.unwrap() })
    };
    let send_report = |report: serde_json::Value| {
        fixture.runtime.block_on(async {
            let mut stream = UnixStream::connect(&socket).await.unwrap();
            stream
                .write_all(&serde_json::to_vec(&report).unwrap())
                .await
                .unwrap();
            stream.shutdown().await.unwrap();
            let mut reply = String::new();
            stream.read_to_string(&mut reply).await.unwrap();
            reply
        })
    };
    let report_checkout = |path: &Path| send_report(serde_json::json!({"worktree": path}));
    let is_standalone = || {
        snapshot()["loose_tabs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tab| tab["layout"]["Leaf"]["session_id"] == terminal.id)
    };

    sidebar.wait_for(|sidebar| {
        sidebar.action_exists("Bot session: Scout")
            && !sidebar.label_exists("Connecting to server…")
    });
    sidebar.click_action("Bot session: Scout");
    sidebar.wait_for(|_| terminal.info().is_ok_and(|info| info.controller_attached));
    let report_activity = |activity| send_report(serde_json::json!({"activity": activity}));
    assert_eq!(report_activity("working"), "activity-set\n");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Agent working"));
    terminal.write(b"printf '\\033]9;4;1;28\\007'\n").unwrap();
    sidebar.wait_for(|sidebar| sidebar.action_exists("Terminal progress: 28%"));
    let title = "Fix split focus";
    assert_eq!(send_report(serde_json::json!({"title": title})), "titled\n");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Bot session: Fix split focus"));
    assert!(sidebar.label_exists("Scout"));
    assert!(sidebar.action_exists("Terminal progress: 28%"));

    let mut focused = sidebar
        .0
        .run_in(|| Platform::get().current_window().is_app_focused);
    sidebar.0.run_in(|| focused.set(false));
    sidebar.0.sync_and_update();
    assert_eq!(report_activity("stopped"), "activity-set\n");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Agent stopped"));
    assert!(!sidebar.action_exists("Terminal progress: 28%"));
    sidebar.0.run_in(|| focused.set(true));
    sidebar.wait_for(|sidebar| !sidebar.action_exists("Agent stopped"));

    assert_eq!(report_activity("working"), "activity-set\n");
    assert_eq!(report_activity("stopped"), "activity-set\n");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Agent stopped"));
    sidebar.click_action("Bot session: Fix split focus");
    sidebar.wait_for(|sidebar| !sidebar.action_exists("Agent stopped"));
    assert_eq!(report_activity("working"), "activity-set\n");
    assert_eq!(
        send_report(serde_json::json!({"title": "Invalid\nTitle"})),
        "Use a single-line panel title of 1 to 72 characters"
    );
    assert_eq!(
        report_checkout(fixture.directory.path()),
        "The reported path is not a Git worktree"
    );
    assert!(is_standalone());
    let split = || {
        send_report(serde_json::json!({"panel": {
            "action": "split", "command": ["/bin/sh"], "direction": "right", "cwd": worktree
        }}))
    };
    assert!(split().contains("Standalone bots cannot be split"));

    assert_eq!(
        report_checkout(&fixture.directory.path().join("project/trunk")),
        "moved\n"
    );
    sidebar.wait_for(|sidebar| !sidebar.action_exists("Bot session: Fix split focus"));
    assert_eq!(report_checkout(&worktree), "moved\n");
    assert_eq!(report_checkout(&worktree), "moved\n");
    assert!(!is_standalone());
    assert!(!sidebar.label_exists("Move panel"));
    sidebar.wait_for(|sidebar| {
        sidebar
            .0
            .find_many(|_, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == title)
                    .map(|_| ())
            })
            .len()
            == 1
    });
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    sidebar.wait_for(|sidebar| {
        let parent = sidebar.worktree_point("three");
        sidebar
            .0
            .find(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == title && node.is_visible())
                    .filter(|_| node.layout().area.center().to_f64().y > parent.y)
                    .map(|_| ())
            })
            .is_some()
    });
    assert!(sidebar.action_exists("Terminal progress: 28%"));
    let document = snapshot();
    let moved = document["projects"][0]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tab| tab["worktree"] == serde_json::json!(worktree))
        .expect("Worktree tab with the moved agent");
    assert_eq!(moved["layout"]["Leaf"]["session_id"], terminal.id);
    assert_eq!(moved["layout"]["Leaf"]["agent"]["profile"]["name"], "Scout");
    assert_eq!(moved["layout"]["Leaf"]["agent"]["title"], title);
    fixture.runtime.block_on(async {
        let sessions = fixture.state.sessions.lock().await;
        assert!(std::sync::Arc::ptr_eq(&terminal, &sessions[&terminal.id]));
        assert!(terminal.is_running());
    });

    let focus = |sidebar: &Sidebar| {
        sidebar.0.run_in(|| {
            *Platform::get()
                .current_window()
                .focused_accessibility_id
                .peek()
        })
    };
    let panels = |sidebar: &Sidebar| {
        let mut panels = sidebar.0.find_many(|node, element| {
            let accessibility = element.accessibility();
            if accessibility.builder.role() != AccessibilityRole::Terminal || !node.is_visible() {
                return None;
            }
            Some((node.layout().area.min_x(), accessibility.a11y_id?))
        });
        panels.sort_by(|first, second| first.0.total_cmp(&second.0));
        panels
    };
    sidebar.click_label(title);
    sidebar.wait_for(|sidebar| panels(sidebar).len() == 1);
    let created: serde_json::Value = serde_json::from_str(&split()).unwrap();
    let child = created["panel_id"].as_str().unwrap();
    sidebar.wait_for(|sidebar| panels(sidebar).len() == 2);
    let panes = panels(&sidebar);
    assert!(panes[0].0 < panes[1].0);
    let caller = panes[0].1;
    sidebar.wait_for(|sidebar| focus(sidebar) == panes[1].1);
    let focus_caller = send_report(serde_json::json!({"panel": {
        "action": "focus", "panel_id": terminal.id
    }}));
    assert_eq!(focus_caller.trim(), r#"{"focus_requested":true}"#);
    sidebar.wait_for(|sidebar| focus(sidebar) == caller);
    let close = send_report(serde_json::json!({"panel": {
        "action": "close", "panel_id": child
    }}));
    assert_eq!(close.trim(), r#"{"closed":true}"#);
    fixture.runtime.block_on(async {
        let sessions = fixture.state.sessions.lock().await;
        assert!(!sessions.contains_key(child));
        assert!(sessions[&terminal.id].is_running());
    });
}

#[test]
fn detected_agent_matches_host_profile_and_can_split() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    fixture.runtime.block_on(async {
        let connection = Connection::connect(&fixture.endpoint, &fixture.api_key, None)
            .await
            .unwrap();
        connection
            .create_agent_profile(&AgentProfileDraft {
                name: "rEsEaRcHeR".into(),
                icon: Some(AgentIcon::OpenCode),
                icon_color: None,
                executable: "/bin/sh".into(),
                args: vec![],
            })
            .await
            .unwrap();
        let terminal = connection.create_session(None).await.unwrap();
        connection
            .control()
            .await
            .send_workspace_command(WorkspaceCommand::OpenTab {
                project: None,
                tab: WorkspaceTab {
                    id: TabId::new(),
                    custom_title: None,
                    group: None,
                    worktree: None,
                    active_leaf: 0,
                    layout: WorkspacePanel::Leaf {
                        cwd: None,
                        session_id: terminal.id,
                        agent: Some(AgentPanel {
                            panel_id: TabId::new(),
                            profile: None,
                            title: None,
                            role: Some(AgentRole::Researcher),
                            activity: None,
                        }),
                    },
                },
            })
            .await
            .unwrap();
    });
    let mut sidebar = fixture.launch();
    let detected_row = |sidebar: &Sidebar| {
        sidebar
            .0
            .find_many(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == "rEsEaRcHeR" && node.is_visible())
                    .map(|_| node.layout().area.center().to_f64())
            })
            .into_iter()
            .max_by(|first, second| first.y.total_cmp(&second.y))
    };
    sidebar.wait_for(|sidebar| {
        detected_row(sidebar).is_some_and(|row| {
            sidebar
                .0
                .find(|node, element| {
                    (element.accessibility().builder.label() == Some("OpenCode")
                        && (node.layout().area.center().to_f64().y - row.y).abs() <= 2.)
                        .then_some(())
                })
                .is_some()
        }) && sidebar
            .0
            .find_many(|_, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == "rEsEaRcHeR")
                    .map(|_| ())
            })
            .len()
            == 2
    });
    assert!(!sidebar.action_exists("Bot session: rEsEaRcHeR"));
    sidebar.0.click_at(detected_row(&sidebar).unwrap());
    let before = fixture
        .runtime
        .block_on(async { fixture.state.sessions.lock().await.len() });
    sidebar.0.send_event(PlatformEvent::Keyboard {
        name: KeyboardEventName::KeyDown,
        key: Key::Character("=".into()),
        code: Code::Equal,
        modifiers: Modifiers::ALT,
    });
    sidebar.wait_for(|_| {
        fixture
            .runtime
            .block_on(async { fixture.state.sessions.lock().await.len() })
            == before + 1
    });
    assert!(!sidebar.action_exists("Split Right chooser"));
}

#[test]
#[cfg(unix)]
fn worktree_splits_open_shells_directly() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.0.click_at(sidebar.worktree_point("three"));
    let checkout = fixture.directory.path().join("project/three");
    let count_shells = || {
        fixture.runtime.block_on(async {
            fixture
                .state
                .sessions
                .lock()
                .await
                .values()
                .filter(|session| {
                    session
                        .info()
                        .is_ok_and(|info| info.cwd == checkout && info.controller_attached)
                })
                .count()
        })
    };
    sidebar.wait_for(|_| count_shells() == 1);
    sidebar.0.send_event(PlatformEvent::Keyboard {
        name: KeyboardEventName::KeyDown,
        key: Key::Character("=".into()),
        code: Code::Equal,
        modifiers: Modifiers::ALT,
    });
    sidebar.wait_for(|_| count_shells() == 2);
    let source = sidebar
        .0
        .find_many(|node, element| {
            ((element as &dyn Any).is::<Terminal>() && node.is_visible())
                .then(|| node.layout().area.center().to_f64())
        })
        .into_iter()
        .min_by(|first, second| first.x.total_cmp(&second.x))
        .unwrap();
    sidebar.open_menu(source);
    sidebar.click_label("Split Down");
    sidebar.wait_for(|_| count_shells() == 3);
    assert!(!sidebar.label_exists("Choose a bot…"));
    let connection = fixture
        .runtime
        .block_on(Connection::connect(
            &fixture.endpoint,
            &fixture.api_key,
            None,
        ))
        .unwrap();
    sidebar.wait_for(|_| {
        fixture.runtime.block_on(async {
            let document = connection
                .workspace_layout()
                .await
                .unwrap()
                .snapshot
                .unwrap();
            let tabs = document["projects"][0]["tabs"].as_array().unwrap();
            let tab = tabs
                .iter()
                .find(|tab| tab["worktree"] == serde_json::json!(checkout))
                .unwrap();
            let layout = &tab["layout"]["Horizontal"];
            layout[0]["Vertical"][0]["Leaf"]["session_id"].is_string()
                && layout[0]["Vertical"][1]["Leaf"]["session_id"].is_string()
                && layout[1]["Leaf"]["session_id"].is_string()
        })
    });
}

#[test]
#[cfg(unix)]
fn worktree_agent_sidebar_focuses_bots_without_hiding_splits() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    fixture.runtime.block_on(async {
        let connection = Connection::connect(&fixture.endpoint, &fixture.api_key, None)
            .await
            .unwrap();
        for (name, icon) in [
            ("Builder", AgentIcon::Wrench),
            ("Reviewer", AgentIcon::Shield),
        ] {
            connection
                .create_agent_profile(&AgentProfileDraft {
                    name: name.into(),
                    icon: Some(icon),
                    icon_color: None,
                    executable: "/bin/sh".into(),
                    args: Vec::new(),
                })
                .await
                .unwrap();
        }
    });
    let mut sidebar = fixture.launch();
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    sidebar.0.click_at(sidebar.worktree_point("three"));
    let checkout = fixture.directory.path().join("project/three");
    let checkout_sessions = || {
        fixture.runtime.block_on(async {
            fixture
                .state
                .sessions
                .lock()
                .await
                .values()
                .filter(|session| session.info().is_ok_and(|info| info.cwd == checkout))
                .map(|session| session.id.clone())
                .collect::<Vec<_>>()
        })
    };
    sidebar.wait_for(|sidebar| {
        checkout_sessions().len() == 1 && !sidebar.label_exists("Connecting to server…")
    });
    let existing = checkout_sessions().pop().unwrap();
    let launch_split = |name, target_session_id, vertical| {
        fixture.runtime.block_on(async {
            let connection = Connection::connect(&fixture.endpoint, &fixture.api_key, None)
                .await
                .unwrap();
            let catalog = connection.agent_catalog().await.unwrap();
            let profile_id = catalog
                .profiles
                .iter()
                .find(|profile| profile.name == name)
                .unwrap()
                .id;
            connection
                .launch_agent(&LaunchAgentRequest {
                    target: AgentTarget::WorktreeSplit {
                        project: fixture.directory.path().join("project"),
                        worktree: checkout.clone(),
                        target_session_id,
                        vertical,
                    },
                    panel_id: TabId::new(),
                    profile_id,
                })
                .await
                .unwrap();
        });
    };
    let focus = |sidebar: &Sidebar| {
        sidebar.0.run_in(|| {
            *Platform::get()
                .current_window()
                .focused_accessibility_id
                .peek()
        })
    };
    launch_split("Builder", existing.clone(), false);
    sidebar.wait_for(|_| checkout_sessions().len() == 2);
    let builder_terminal = checkout_sessions()
        .into_iter()
        .find(|id| id != &existing)
        .unwrap();
    launch_split("Reviewer", builder_terminal.clone(), true);
    sidebar.wait_for(|sidebar| {
        checkout_sessions().len() == 3
            && ["Builder", "Reviewer"].iter().all(|name| {
                sidebar
                    .0
                    .find_many(|_, element| {
                        Label::try_downcast(element)
                            .filter(|label| &label.text == name)
                            .map(|_| ())
                    })
                    .len()
                    == 2
            })
    });

    let bot_row = |sidebar: &Sidebar, name: &str| {
        let worktree = sidebar.worktree_point("three");
        sidebar
            .0
            .find(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| {
                        label.text == name && f64::from(node.layout().area.center().y) > worktree.y
                    })
                    .map(|_| node.layout().area.center().to_f64())
            })
            .expect("Worktree bot panel")
    };
    sidebar.0.click_at(bot_row(&sidebar, "Builder"));
    sidebar.0.sync_and_update();
    let builder = focus(&sidebar);
    fixture.runtime.block_on(async {
        fixture.state.sessions.lock().await[&builder_terminal]
            .write(b"printf '\\033]9;4;1;47\\007'\n")
            .unwrap();
    });
    sidebar.0.click_at(bot_row(&sidebar, "Reviewer"));
    sidebar.0.sync_and_update();
    let reviewer = focus(&sidebar);
    assert_ne!(builder, reviewer);
    sidebar.wait_for(|sidebar| sidebar.action_exists("Terminal progress: 47%"));
    let progress = sidebar
        .action_area("Terminal progress: 47%")
        .center()
        .to_f64();
    assert!((progress.y - bot_row(&sidebar, "Builder").y).abs() <= 2.);
    assert!((progress.y - sidebar.worktree_point("three").y).abs() > 20.);
    let layout = |sidebar: &Sidebar| {
        let mut panes = sidebar.0.find_many(|node, element| {
            ((element as &dyn Any).is::<Terminal>() && node.is_visible())
                .then(|| node.layout().area)
        });
        panes.sort_by(|first, second| first.min_x().total_cmp(&second.min_x()));
        panes
    };
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    let original_layout = layout(&sidebar);
    assert_eq!(original_layout.len(), 3);
    assert!(
        original_layout.iter().any(|top| original_layout
            .iter()
            .any(|bottom| { top.min_x() == bottom.min_x() && top.max_y() <= bottom.min_y() })),
        "The down split places the second bot below its source pane"
    );
    for (name, expected_focus) in [("Builder", builder), ("Reviewer", reviewer)] {
        sidebar.0.click_at(bot_row(&sidebar, name));
        sidebar.wait_for(|sidebar| focus(sidebar) == expected_focus);
        assert_eq!(layout(&sidebar), original_layout);
        assert!(!sidebar.label_exists("Show splits"));
    }
    sidebar.open_menu(sidebar.label_point("Builder"));
    sidebar.click_label("Edit bot");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Edit Bot"));
    sidebar.click_action("Pi Agent");
    sidebar.click_label("Save");
    sidebar.wait_for(|sidebar| {
        if sidebar.label_exists("Edit Bot") {
            return false;
        }
        let panel = bot_row(sidebar, "Builder");
        sidebar
            .0
            .find(|node, element| {
                if element.accessibility().builder.label() != Some("Pi Agent") {
                    return None;
                }
                let icon = node.layout().area.center().to_f64();
                ((icon.y - panel.y).abs() <= 2. && icon.x < panel.x).then_some(())
            })
            .is_some()
    });
    assert_eq!(layout(&sidebar), original_layout);
    assert_eq!(checkout_sessions().len(), 3);

    sidebar.open_menu(sidebar.worktree_point("existing"));
    sidebar.click_label("New group");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Group"));
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    assert_eq!(
        sidebar.label_area("Group").min_x(),
        sidebar.worktree_area("three").min_x()
    );
    let expanded_position = bot_row(&sidebar, "Builder").y;
    sidebar.click_label("Group");
    sidebar.wait_for(|sidebar| !sidebar.paragraph_exists("existing"));
    let collapsed_position = bot_row(&sidebar, "Builder").y;
    assert_eq!(expanded_position - collapsed_position, 32.);
    sidebar.click_label("Group");
    sidebar.wait_for(|sidebar| sidebar.paragraph_exists("existing"));
    assert_eq!(bot_row(&sidebar, "Builder").y, expanded_position);

    for (name, count) in [("Builder", 2), ("Reviewer", 1)] {
        sidebar.open_menu(bot_row(&sidebar, name));
        sidebar.click_label("Close");
        sidebar.wait_for(|_| checkout_sessions().len() == count);
    }
    assert_eq!(checkout_sessions(), [existing]);
}

#[test]
fn worktree_agent_sidebar_scrolls_without_moving_footer() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch_at_height(400.);
    sidebar.wait_for(|sidebar| sidebar.label_exists("Bots"));
    let bots = sidebar.label_point("Bots");
    let dirty = sidebar.worktree_point("three");
    assert!(bots.y < dirty.y);
    let footer = sidebar.action_area("Settings");
    let scroll = sidebar
        .0
        .find(|node, element| {
            (element.accessibility().builder.role() == AccessibilityRole::ScrollView
                && node.layout().area.min_x() < 30.)
                .then(|| node.layout().area.center().to_f64())
        })
        .expect("Sidebar scroll view");
    sidebar.0.move_cursor_to(scroll);
    sidebar.0.sync_and_update();
    for _ in 0..6 {
        sidebar.0.send_event(PlatformEvent::Wheel {
            name: WheelEventName::Wheel,
            scroll: (0., -60.).into(),
            cursor: scroll,
            delta: WheelDelta::Line,
            source: WheelSource::Wheel,
            phase: TouchPhase::Moved,
        });
        sidebar.0.poll_n(Duration::from_millis(16), 3);
    }
    sidebar
        .wait_for(|sidebar| sidebar.paragraph_exists("unknown") && !sidebar.label_exists("Bots"));
    assert_eq!(sidebar.action_area("Settings"), footer);
    sidebar.0.scroll_at(scroll, (0., 300.));
    sidebar.wait_for(|sidebar| sidebar.label_exists("Bots"));
    assert_eq!(sidebar.label_point("Bots"), bots);
    assert_eq!(sidebar.action_area("Settings"), footer);
}

#[test]
fn worktree_agent_saves_a_multiline_command_as_literal_arguments_without_launching() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.wait_for(|sidebar| sidebar.label_exists("Bots"));
    sidebar.0.poll_n(Duration::from_millis(16), 8);
    sidebar.hover_label("project");
    assert!(!sidebar.action_exists("Add bot"));
    sidebar.hover_label("Bots");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Add bot"));
    assert_eq!(
        sidebar.label_area("Bots").min_x(),
        sidebar.label_area("project").min_x()
    );
    assert_eq!(
        sidebar.label_point("project").y - sidebar.label_point("Bots").y,
        32.
    );
    assert!(
        (sidebar.action_area("Add bot").center().y - sidebar.label_point("Bots").y as f32).abs()
            < 3.
    );
    sidebar.0.poll_n(Duration::from_millis(16), 8);
    sidebar.click_action("Add bot");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Add bot · Archive server"));
    let area_for = |role| {
        sidebar
            .0
            .find(|node, element| {
                (element.accessibility().builder.role() == role).then(|| node.layout().area)
            })
            .expect("Bot editor element")
    };
    let dialog = area_for(AccessibilityRole::Dialog);
    let command = area_for(AccessibilityRole::MultilineTextInput);
    let left_gutter = command.min_x() - dialog.min_x();
    let right_gutter = dialog.max_x() - command.max_x();
    assert!(left_gutter > 0. && (right_gutter - left_gutter).abs() <= 2.);
    assert!(sidebar.action_area("Book").min_y() > sidebar.action_area("Brain").min_y());
    assert!(sidebar.action_exists("Pi Agent"));
    assert!(sidebar.action_exists("OpenCode"));
    sidebar.click_action("Claude Code");
    assert!(!sidebar.action_exists("Violet icon color"));
    sidebar.click_action("Shield");
    sidebar.click_action("Violet icon color");
    sidebar.fill_input("Bot name", "Reviewer");
    sidebar.fill_input(
        "Executable and arguments",
        "/bin/sh\n--append-system-prompt \"Your name is Builder\"\n'$HOME' ''",
    );
    let before = fixture
        .runtime
        .block_on(async { fixture.state.sessions.lock().await.len() });
    sidebar.click_label("Save");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Reviewer"));
    assert!(!sidebar.label_exists("Edit bot"));
    sidebar.open_menu(sidebar.label_point("Reviewer"));
    sidebar.click_label("Edit bot");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Edit Bot"));
    sidebar.click_label("Save");
    sidebar.wait_for(|sidebar| !sidebar.label_exists("Edit Bot"));

    fixture.runtime.block_on(async {
        let connection = Connection::connect(&fixture.endpoint, &fixture.api_key, None)
            .await
            .unwrap();
        let catalog = connection.agent_catalog().await.unwrap();
        let profile = connection
            .agent_profile(catalog.profiles[0].id)
            .await
            .unwrap();
        assert_eq!(profile.revision, 2);
        assert_eq!(profile.draft.executable, "/bin/sh");
        assert_eq!(profile.draft.icon, Some(AgentIcon::Shield));
        assert_eq!(profile.draft.icon_color, Some(AgentIconColor::Violet));
        assert_eq!(catalog.profiles[0].icon_color, Some(AgentIconColor::Violet));
        assert_eq!(
            profile.draft.args,
            [
                "--append-system-prompt",
                "Your name is Builder",
                "$HOME",
                ""
            ]
        );
        assert_eq!(fixture.state.sessions.lock().await.len(), before);
    });
}

#[test]
fn desktop_sidebar_places_git_diff_under_the_worktree_name() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.wait_for(|sidebar| sidebar.label_exists("3w") && sidebar.label_exists("+1"));
    let title = sidebar.worktree_area("three");
    let age = sidebar.label_area("3w");
    let added = sidebar.label_area("+1");
    assert!((age.center().y - title.center().y).abs() <= 2.);
    assert!(age.min_x() >= title.max_x());
    assert!(added.min_y() >= title.max_y());
    assert!(!sidebar.label_exists("−0"));
    assert!(added.max_y() < sidebar.worktree_area("six").min_y());
}

#[test]
fn desktop_sidebar_shows_only_active_worktrees_by_default() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch_with_defaults(900.);
    assert!(!sidebar.paragraph_exists("three"));
    assert!(!sidebar.paragraph_exists("six"));

    sidebar.project_action("Show all worktrees");
    sidebar
        .wait_for(|sidebar| sidebar.paragraph_exists("three") && sidebar.paragraph_exists("six"));
    sidebar.0.click_at(sidebar.worktree_point("three"));
    let checkout = fixture.directory.path().join("project/three");
    sidebar.wait_for(|_| {
        fixture.runtime.block_on(async {
            fixture
                .state
                .sessions
                .lock()
                .await
                .values()
                .any(|session| session.info().is_ok_and(|info| info.cwd == checkout))
        })
    });
    sidebar.project_action("Show only active worktrees");
    sidebar
        .wait_for(|sidebar| sidebar.paragraph_exists("three") && !sidebar.paragraph_exists("six"));
}

#[test]
fn sidebar_opens_add_project_and_settings() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    sidebar.click_action("Add project");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Add Project"));
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    sidebar.click_label("Cancel");
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    sidebar.click_action("Settings");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Metrics overlays are unavailable."));
    sidebar.0.poll_n(Duration::from_millis(16), 20);

    let dialog = sidebar
        .0
        .find(|node, element| {
            (element.accessibility().builder.role() == AccessibilityRole::Dialog
                && node.is_visible())
            .then(|| node.layout().area)
        })
        .expect("Missing settings dialog");
    let navigation = sidebar.action_area("Settings navigation");
    assert_eq!(navigation.min_x(), dialog.min_x());
    assert_eq!(navigation.min_y(), dialog.min_y());
    assert_eq!(navigation.max_y(), dialog.max_y());

    sidebar.click_action("About");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Copy config path"));
    assert!(sidebar.label_exists(&format!("Version {}", env!("CARGO_PKG_VERSION"))));
    assert!(sidebar.label_exists("Website"));
    assert!(sidebar.label_exists("Source code"));
    sidebar.click_action("Close settings");
    sidebar.0.poll_n(Duration::from_millis(16), 20);
    assert!(!sidebar.label_exists("Copy config path"));
}

#[test]
fn sidebar_removes_a_worktree_archived_by_another_client() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    assert!(sidebar.paragraph_exists("six"));
    let root = fixture.directory.path().join("project");
    fixture.runtime.block_on(async {
        let other = Connection::connect(&fixture.endpoint, &fixture.api_key, None)
            .await
            .unwrap();
        other
            .archive_worktrees(&root.join("trunk"), &[root.join("six")], false, false)
            .await
            .unwrap();
    });
    sidebar.wait_for(|sidebar| !sidebar.paragraph_exists("six"));
    assert!(sidebar.paragraph_exists("three"));
}

#[test]
fn archive_worktrees_submenus_apply_pr_status_and_inactive_filters() {
    for (selection, expected) in [
        ("Have been merged", vec!["existing", "merged"]),
        ("Have closed PRs", vec!["closed"]),
        (
            "2 weeks",
            vec!["existing", "merged", "three", "six", "ten", "seventeen"],
        ),
        (
            "4 weeks",
            vec!["existing", "merged", "six", "ten", "seventeen"],
        ),
        (
            "2 weeks and no changes",
            vec!["existing", "merged", "ten", "seventeen"],
        ),
        ("8 weeks", vec!["existing", "merged", "ten", "seventeen"]),
        ("16 weeks", vec!["existing", "merged", "seventeen"]),
    ] {
        let fixture = ArchiveFixture::new();
        let _runtime_guard = fixture.runtime.enter();
        let mut sidebar = fixture.launch();
        sidebar.open_project_menu();
        sidebar.hover_label("Archive worktrees");
        if !matches!(selection, "Have been merged" | "Have closed PRs") {
            sidebar.hover_label("Are inactive");
        }
        sidebar.click_label(selection);
        if selection == "2 weeks" {
            sidebar.wait_for(|sidebar| sidebar.label_exists("Archive worktrees with changes?"));
            sidebar.click_label("Archive and discard changes");
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        sidebar.wait_for(|sidebar| {
            let archived = fixture.archived();
            assert!(
                archived == expected || Instant::now() < deadline,
                "{selection}: expected {expected:?}, got {archived:?}"
            );
            archived == expected && expected.iter().all(|name| !sidebar.paragraph_exists(name))
        });
        assert!(sidebar.paragraph_exists("main"));
        assert!(sidebar.paragraph_exists("recent"));
        assert!(sidebar.paragraph_exists("unknown"));
        if selection == "2 weeks and no changes" {
            assert!(sidebar.paragraph_exists("three"));
            assert!(sidebar.paragraph_exists("six"));
        }
        for name in expected {
            assert!(!sidebar.paragraph_exists(name), "{selection}: {name}");
        }
    }
}

#[test]
fn archived_worktrees_stay_removed_after_reopening_and_can_be_recreated_from_branches() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.open_project_menu();
    sidebar.hover_label("Archive worktrees");
    sidebar.click_label("Have been merged");
    sidebar.wait_for(|sidebar| {
        fixture.archived() == ["existing", "merged"] && !sidebar.paragraph_exists("merged")
    });
    let main = fixture.directory.path().join("project/trunk");
    assert!(ArchiveFixture::git(&main, &["branch", "--list", "merged"]).contains("merged"));
    drop(sidebar);

    let mut sidebar = fixture.launch();
    sidebar.wait_for(|sidebar| sidebar.paragraph_exists("three"));
    assert!(!sidebar.paragraph_exists("merged"));
    assert!(!sidebar.paragraph_exists("existing"));
    sidebar.project_action("Filter worktrees");
    sidebar.fill_input("Filter worktrees and branches", "existing");
    let branch_action = "Create worktree for branch existing";
    sidebar.wait_for(|sidebar| sidebar.action_exists(branch_action));
    let row = sidebar
        .0
        .query(&find::predicate(branch_action, |node, element| {
            element.accessibility().builder.label() == Some(branch_action) && node.is_visible()
        }))
        .get();
    let row_area = row.layout().area;
    let branch_name = row.query(&find::text("existing")).get();
    let name_area = branch_name.layout().area;
    let branch_font_size = Paragraph::try_downcast(branch_name.element().as_ref())
        .unwrap()
        .text_style_data
        .font_size;
    let icon = find::element_type::<ImageElement>();
    let branch_icon = row.query(&icon).get().center();
    let badge_area = row.query(&find::text("branch")).get().layout().area;
    assert!(!name_area.is_empty() && row_area.contains_rect(&name_area));
    assert!(!badge_area.is_empty() && row_area.contains_rect(&badge_area));
    assert!(name_area.max_x() <= badge_area.min_x());

    sidebar.replace_text("three");
    sidebar.wait_for(|sidebar| sidebar.paragraph_exists("three"));
    assert!(!sidebar.action_exists("Create worktree for branch three"));
    let worktree_name = find::text("three");
    let worktree_row = sidebar
        .0
        .query(&find::predicate(
            "three worktree button",
            |node, element| {
                element.accessibility().builder.role() == AccessibilityRole::Button
                    && node.query(&worktree_name).first().is_some()
            },
        ))
        .get();
    let active_name = worktree_row.query(&worktree_name).get();
    let active_font_size = Paragraph::try_downcast(active_name.element().as_ref())
        .unwrap()
        .text_style_data
        .font_size;
    assert_eq!(branch_font_size, active_font_size);
    assert_eq!(branch_icon.x, worktree_row.query(&icon).get().center().x);
    assert_eq!(name_area.min_x(), active_name.layout().area.min_x());

    sidebar.replace_text("merged");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Create worktree for branch merged"));
    sidebar.click_action("Create worktree for branch merged");
    let restored = fixture.directory.path().join("project/merged");
    sidebar.wait_for(|sidebar| {
        restored.exists()
            && sidebar.paragraph_exists("merged")
            && !sidebar.action_exists("Create worktree for branch merged")
    });
    sidebar.project_action("Stop filtering worktrees");
    assert!(!sidebar.action_exists("Create worktree for branch existing"));
    assert_eq!(
        ArchiveFixture::git(&restored, &["branch", "--show-current"]).trim(),
        "merged"
    );
}

#[test]
fn dirty_worktree_archive_can_be_cancelled_without_removing_files() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    let dirty = fixture.directory.path().join("project/three");
    sidebar.0.poll_n(Duration::from_millis(20), 20);
    sidebar.0.click_at(sidebar.worktree_point("three"));
    sidebar.0.sync_and_update();
    sidebar.wait_for(|_| {
        block_on(fixture.state.sessions.lock())
            .values()
            .any(|session| {
                session
                    .info()
                    .is_ok_and(|info| PathBuf::from(info.cwd) == dirty)
            })
    });
    let session = block_on(fixture.state.sessions.lock())
        .values()
        .find(|session| {
            session
                .info()
                .is_ok_and(|info| PathBuf::from(info.cwd) == dirty)
        })
        .unwrap()
        .clone();
    sidebar.open_menu(sidebar.worktree_point("three"));
    sidebar.click_label("Archive");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Archive worktrees with changes?"));
    assert!(fixture.archived().is_empty());
    assert!(!session.info().unwrap().exited);
    sidebar.click_label("Cancel");
    assert!(fixture.archived().is_empty());
    assert!(!session.info().unwrap().exited);
    assert_eq!(
        std::fs::read_to_string(dirty.join("unfinished.txt")).unwrap(),
        "keep this work"
    );
    assert!(sidebar.paragraph_exists("three"));

    sidebar.open_menu(sidebar.worktree_point("three"));
    sidebar.click_label("Archive");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Archive worktrees with changes?"));
    sidebar.click_label("Archive and discard changes");
    sidebar.wait_for(|sidebar| !dirty.exists() && !sidebar.paragraph_exists("three"));
    assert!(session.info().unwrap().exited);
    assert!(!block_on(fixture.state.sessions.lock()).contains_key(&session.id));
}

#[test]
fn worktree_menu_moves_and_removes_worktrees_from_groups() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.0.poll_n(Duration::from_millis(16), 40);
    sidebar.open_menu(sidebar.worktree_point("recent"));
    sidebar.click_label("New group");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Group"));
    sidebar.0.poll_n(Duration::from_millis(16), 40);

    let group_header = sidebar.label_point("Group");
    sidebar.open_menu(sidebar.worktree_point("three"));
    let menu_labels = [
        "Copy path",
        "Open in GitHub",
        "New group",
        "Move to group",
        "Archive",
    ];
    assert!(
        menu_labels
            .windows(2)
            .all(|pair| { sidebar.label_point(pair[0]).y < sidebar.label_point(pair[1]).y })
    );

    sidebar.hover_label("Move to group");
    let group_destination = sidebar
        .0
        .find(|node, element| {
            Label::try_downcast(element)
                .filter(|label| label.text == "Group" && node.is_visible())
                .map(|_| node.layout().area.center().to_f64())
                .filter(|point| *point != group_header)
        })
        .expect("Missing Group destination in Move to group");
    sidebar.0.click_at(group_destination);
    sidebar.0.sync_and_update();
    sidebar.wait_for(|_| {
        fixture.groups()
            == serde_json::json!([
                {"name": "Group", "worktrees": ["recent", "three"], "collapsed": false}
            ])
    });
    sidebar.0.poll_n(Duration::from_millis(16), 40);

    let group_header = sidebar.label_point("Group");
    sidebar.open_menu(sidebar.worktree_point("three"));
    let remove = sidebar.label_point("Remove from group");
    assert!(sidebar.label_point("Open in GitHub").y < remove.y);
    assert!(remove.y < sidebar.label_point("New group").y);
    sidebar.hover_label("Move to group");
    assert!(
        sidebar
            .0
            .find(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == "Group" && node.is_visible())
                    .map(|_| node.layout().area.center().to_f64())
                    .filter(|point| *point != group_header)
            })
            .is_some()
    );

    sidebar.click_label("Remove from group");
    sidebar.wait_for(|_| {
        fixture.groups()
            == serde_json::json!([
                {"name": "Group", "worktrees": ["recent"], "collapsed": false}
            ])
    });
}

#[test]
fn dropping_worktrees_on_rows_updates_persisted_group_membership() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.0.poll_n(Duration::from_millis(16), 40);
    sidebar.open_menu(sidebar.worktree_point("recent"));
    sidebar.click_label("New group");
    sidebar.wait_for(|_| {
        fixture.groups()
            == serde_json::json!([
                {"name": "Group", "worktrees": ["recent"], "collapsed": false}
            ])
    });
    sidebar.0.poll_n(Duration::from_millis(16), 40);
    sidebar.open_menu(sidebar.worktree_point("three"));
    sidebar.click_label("New group");
    sidebar.wait_for(|_| {
        fixture.groups()
            == serde_json::json!([
                {"name": "Group", "worktrees": ["recent"], "collapsed": false},
                {"name": "Group 2", "worktrees": ["three"], "collapsed": false}
            ])
    });

    sidebar.drag_worktree("recent", "three");
    sidebar.wait_for(|_| {
        fixture.groups()
            == serde_json::json!([
                {"name": "Group 2", "worktrees": ["three", "recent"], "collapsed": false}
            ])
    });

    sidebar.0.poll_n(Duration::from_millis(16), 40);
    sidebar.click_label("Group 2");
    sidebar.wait_for(|sidebar| {
        !sidebar.paragraph_exists("recent") && !sidebar.paragraph_exists("three")
    });
    assert!(sidebar.paragraph_exists("six"));
    sidebar.0.poll_n(Duration::from_millis(16), 40);
    sidebar.click_label("Group 2");
    sidebar.wait_for(|sidebar| {
        sidebar.paragraph_exists("recent") && sidebar.paragraph_exists("three")
    });

    sidebar.drag_worktree("recent", "six");
    sidebar.wait_for(|_| {
        fixture.groups()
            == serde_json::json!([
                {"name": "Group 2", "worktrees": ["three"], "collapsed": false}
            ])
    });

    sidebar.drag_worktree("three", "main");
    sidebar.wait_for(|_| fixture.groups() == serde_json::json!([]));
}

#[test]
fn worktree_group_renaming_commits_on_enter_and_blur_and_cancels_on_escape() {
    let fixture = ArchiveFixture::new();
    let _runtime_guard = fixture.runtime.enter();
    let mut sidebar = fixture.launch();
    sidebar.0.poll_n(Duration::from_millis(20), 20);
    let cursor = sidebar
        .0
        .find(|node, element| {
            Paragraph::try_downcast(element)
                .filter(|paragraph| {
                    paragraph
                        .spans
                        .iter()
                        .map(|span| span.text.as_ref())
                        .collect::<String>()
                        == "recent"
                })
                .map(|_| node.layout().area.center().to_f64())
        })
        .unwrap();
    sidebar.open_menu(cursor);
    sidebar.click_label("New group");
    sidebar.wait_for(|sidebar| sidebar.label_exists("Group"));

    for (title, replacement, key) in [
        ("Group", "Renamed worktrees", Some(NamedKey::Enter)),
        (
            "Renamed worktrees",
            "Discarded worktrees",
            Some(NamedKey::Escape),
        ),
        ("Renamed worktrees", "Blurred worktrees", None),
    ] {
        sidebar.0.poll_n(Duration::from_millis(16), 40);
        sidebar.open_menu(sidebar.label_point(title));
        sidebar.click_label("Rename");
        sidebar.replace_text(replacement);
        if let Some(key) = key {
            sidebar.0.press_key(Key::Named(key));
        } else {
            sidebar.0.click_at((600., 300.));
        }
        let expected = if key == Some(NamedKey::Escape) {
            title
        } else {
            replacement
        };
        sidebar.wait_for(|sidebar| sidebar.label_exists(expected));
        assert!(sidebar.paragraph_exists("recent"));
    }
    assert!(!sidebar.label_exists("Discarded worktrees"));
    assert!(!sidebar.paragraph_exists("Discarded worktrees"));
}
