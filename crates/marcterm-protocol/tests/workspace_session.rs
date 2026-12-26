use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use marcterm_protocol::{
    AgentIcon, AgentIconColor, AgentPanel, AgentProfileSummary, AgentTarget, TabId,
    WorkspaceCommand, WorkspaceLayout, WorkspacePanel, WorkspaceProject, WorkspaceSessionInfo,
    WorkspaceTab,
};
use serde_json::json;

#[test]
fn older_session_metadata_has_no_known_age_or_projects() {
    let session: WorkspaceSessionInfo = serde_json::from_value(json!({
        "id": "s1", "name": "Work"
    }))
    .unwrap();
    assert_eq!(session.age_at(UNIX_EPOCH), None);
    assert!(session.projects.is_empty());
}

#[test]
fn session_timestamp_is_unix_seconds_and_future_sessions_have_zero_age() {
    let metadata = json!({ "id": "s1", "name": "Work", "saved_at": 100, "projects": ["repo"] });
    let session: WorkspaceSessionInfo = serde_json::from_value(metadata.clone()).unwrap();
    assert_eq!(serde_json::to_value(&session).unwrap(), metadata);
    assert_eq!(
        session.age_at(UNIX_EPOCH + Duration::from_secs(150)),
        Some(Duration::from_secs(50))
    );
    assert_eq!(session.age_at(UNIX_EPOCH), Some(Duration::ZERO));
}

#[test]
fn agent_panel_metadata_stays_with_its_leaf_when_swapped() {
    let project = PathBuf::from("/project");
    let worktree = PathBuf::from("/worktree");
    let tab_id = TabId::new();
    let panel_id = TabId::new();
    let profile_id = TabId::new();
    let mut workspace = WorkspaceLayout {
        projects: vec![WorkspaceProject {
            root: project.clone(),
            tabs: vec![WorkspaceTab {
                id: tab_id,
                worktree: Some(worktree.clone()),
                custom_title: None,
                group: None,
                layout: WorkspacePanel::Leaf {
                    cwd: Some(worktree.clone()),
                    session_id: "shell".into(),
                    agent: None,
                },
                active_leaf: 0,
            }],
        }],
        ..WorkspaceLayout::default()
    };
    workspace
        .publish_agent(
            &AgentTarget::WorktreeSplit {
                project,
                worktree: worktree.clone(),
                target_session_id: "shell".into(),
                vertical: false,
            },
            AgentPanel {
                panel_id,
                title: None,
                activity: None,
                profile: AgentProfileSummary {
                    id: profile_id,
                    name: "Reviewer".into(),
                    icon: Some(AgentIcon::Shield),
                    icon_color: Some(AgentIconColor::Violet),
                },
            },
            worktree.clone(),
            "bot".into(),
        )
        .unwrap();
    workspace
        .apply(WorkspaceCommand::SwapPanels {
            tab_id,
            first: "shell".into(),
            second: "bot".into(),
        })
        .unwrap();
    workspace.validate().unwrap();
    assert_eq!(
        serde_json::to_value(&workspace.projects[0].tabs[0].layout).unwrap(),
        json!({
            "Horizontal": [
                {"Leaf": {"cwd": worktree, "session_id": "bot", "agent": {
                    "panel_id": panel_id, "profile": {"id": profile_id, "name": "Reviewer", "icon": "shield", "icon_color": "violet"}
                }}},
                {"Leaf": {"cwd": worktree, "session_id": "shell"}}
            ]
        })
    );
}

#[test]
fn agent_panel_standalone_rejects_split_and_conflicting_publication() {
    let mut workspace = WorkspaceLayout::default();
    let panel_id = TabId::new();
    let agent = AgentPanel {
        panel_id,
        title: None,
        activity: None,
        profile: AgentProfileSummary {
            id: TabId::new(),
            name: "Reviewer".into(),
            icon: None,
            icon_color: None,
        },
    };
    let cwd = PathBuf::from("/runs/one");
    workspace
        .publish_agent(
            &AgentTarget::Standalone,
            agent.clone(),
            cwd.clone(),
            "bot".into(),
        )
        .unwrap();
    assert!(
        workspace
            .publish_agent(&AgentTarget::Standalone, agent, cwd, "duplicate".into())
            .is_err()
    );
    assert!(
        workspace
            .apply(WorkspaceCommand::SplitPanel {
                tab_id: panel_id,
                target: "bot".into(),
                session_id: "shell".into(),
                cwd: None,
                vertical: false,
            })
            .is_err()
    );
    assert_eq!(workspace.session_ids(), ["bot"]);
}
