use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use axum::Json;
use axum::routing::post;
use freya::prelude::*;
use freya_testing::prelude::*;
use futures::executor::block_on;
use marcterm_client::Connection;
use marcterm_desktop::shell::DesktopShell;
use marcterm_projects::{DiffStats, ProjectInfo, PullRequestInfo, PullRequestStatus, Worktree};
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
    fn new() -> Self {
        Self::configured(false)
    }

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

    fn configured(plugins: bool) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let project = ProjectInfo {
            root: directory.path().join("project"),
            main: directory.path().join("project/main"),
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
            let mut worktree = Worktree::placeholder(project.root.join(name));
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
        if plugins {
            let root = directory.path().join("server-plugins");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("init.lua"),
                "return { plugins = { { id = 'sidebar-plugin', entry = 'plugin.lua' } } }",
            )
            .unwrap();
            std::fs::write(root.join("plugin.lua"), "return { version = '1.2.3' }").unwrap();
            runtime
                .block_on(state.initialize_plugins(Some(root), None))
                .unwrap();
        }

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
        let path = self.profile_path.clone();
        let mut sidebar = Sidebar(
            TestingRunner::new(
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
            .0,
        );
        sidebar.wait_for(|sidebar| sidebar.label_exists("Archive server"));
        sidebar.click_label("Archive server");
        sidebar.wait_for(|sidebar| sidebar.paragraph_exists("16-character API key"));
        sidebar.fill_input("16-character API key", &self.api_key);
        sidebar.click_label("Connect");
        sidebar.wait_for(|sidebar| sidebar.label_exists("New session"));
        sidebar.0.poll_n(Duration::from_millis(16), 20);
        if sidebar.label_exists("Unnamed session") {
            sidebar.click_label("Unnamed session");
        } else {
            sidebar.click_label("New session");
            sidebar.wait_for(|sidebar| !sidebar.label_exists("New session"));
            sidebar.0.poll_n(Duration::from_millis(16), 20);
            sidebar.click_action("Add project");
            sidebar.wait_for(|sidebar| sidebar.paragraph_exists("~/Projects/myproject"));
            sidebar.fill_input(
                "~/Projects/myproject",
                &self.directory.path().join("project").display().to_string(),
            );
            sidebar.click_label("Add");
        }
        sidebar.wait_for(|sidebar| sidebar.paragraph_exists("three"));
        sidebar
    }

    fn groups(&self) -> serde_json::Value {
        std::fs::read_dir(self.directory.path().join("session-workspaces"))
            .ok()
            .and_then(|entries| {
                entries
                    .filter_map(Result::ok)
                    .find_map(|entry| std::fs::read(entry.path().join("project-prefs.json")).ok())
            })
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
        self.0
            .find(|node, element| {
                Label::try_downcast(element)
                    .filter(|label| label.text == text)
                    .map(|_| node.layout().area.center().to_f64())
            })
            .unwrap_or_else(|| panic!("Missing label: {text}"))
    }

    fn worktree_point(&self, text: &str) -> CursorPoint {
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
                    .map(|_| node.layout().area.center().to_f64())
            })
            .unwrap_or_else(|| panic!("Missing worktree: {text}"))
    }

    fn drag_worktree(&mut self, source: &str, target: &str) {
        self.0.poll_n(Duration::from_millis(16), 40);
        let source = self.worktree_point(source);
        let target = self.worktree_point(target);
        self.0.press_cursor(source);
        self.0.move_cursor(target);
        self.0.release_cursor(target);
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
        self.0.click_cursor(point);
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
        self.0.click_cursor(point);
        self.0.sync_and_update();
        self.0.poll_n(Duration::from_millis(16), 20);
    }

    fn click_action(&mut self, name: &str) {
        let point = self.action_area(name).center().to_f64();
        self.0.move_cursor(point);
        self.0.sync_and_update();
        self.0.click_cursor(point);
        self.0.sync_and_update();
    }

    fn hover_label(&mut self, text: &str) {
        let point = self.label_point(text);
        self.0.move_cursor(point);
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
        self.0.click_cursor(point);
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
                self.0.find_many(|_, element| element
                    .accessibility()
                    .builder
                    .label()
                    .map(str::to_owned))
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn sidebar_add_project_button_and_settings_show_connected_server_plugins() {
    {
        let fixture = ArchiveFixture::configured(true);
        let _runtime_guard = fixture.runtime.enter();
        let mut sidebar = fixture.launch();
        sidebar.0.poll_n(Duration::from_millis(16), 20);
        sidebar.click_action("Add project");
        sidebar.wait_for(|sidebar| sidebar.label_exists("Add Project"));
        sidebar.0.poll_n(Duration::from_millis(16), 20);
        sidebar.click_label("Cancel");
        sidebar.0.poll_n(Duration::from_millis(16), 20);
        sidebar.click_action("Settings");
        sidebar.wait_for(|sidebar| sidebar.label_exists("sidebar-plugin"));
        assert!(!sidebar.label_exists("Version 1.2.3"));
        assert!(!sidebar.label_exists("Version not specified"));
        sidebar.0.poll_n(Duration::from_millis(16), 20);
        sidebar.click_action("About");
        sidebar.wait_for(|sidebar| sidebar.label_exists("Copy config path"));
        assert!(sidebar.label_exists(&format!("Version {}", env!("CARGO_PKG_VERSION"))));
        assert!(sidebar.label_exists("Website"));
        assert!(sidebar.label_exists("Source code"));
        sidebar.click_action("Close settings");
        sidebar.0.poll_n(Duration::from_millis(16), 20);
        assert!(!sidebar.label_exists("Copy config path"));
    }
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
            .archive_worktrees(&root.join("main"), &[root.join("six")], false, false)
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
    let main = fixture.directory.path().join("project/main");
    assert!(ArchiveFixture::git(&main, &["branch", "--list", "merged"]).contains("merged"));
    drop(sidebar);

    let mut sidebar = fixture.launch();
    sidebar.wait_for(|sidebar| sidebar.paragraph_exists("three"));
    assert!(!sidebar.paragraph_exists("merged"));
    assert!(!sidebar.paragraph_exists("existing"));
    sidebar.project_action("Filter worktrees");
    sidebar.fill_input("Filter worktrees and branches", "existing");
    sidebar.wait_for(|sidebar| sidebar.action_exists("Create worktree for branch existing"));
    sidebar.replace_text("three");
    sidebar.wait_for(|sidebar| sidebar.paragraph_exists("three"));
    assert!(!sidebar.action_exists("Create worktree for branch three"));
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
    sidebar.0.click_cursor(sidebar.worktree_point("three"));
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
            sidebar.0.click_cursor((600., 300.));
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
