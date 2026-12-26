use std::path::PathBuf;

use marcterm_protocol::{
    AgentIcon, AgentIconColor, AgentPanel, AgentProfileSummary, AgentTarget, TabId,
    WorkspaceCommand, WorkspaceLayout, WorkspacePanel, WorkspaceProject, WorkspaceTab,
};
use serde_json::json;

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
                role: None,
                profile: Some(AgentProfileSummary {
                    id: profile_id,
                    name: "Reviewer".into(),
                    icon: Some(AgentIcon::Shield),
                    icon_color: Some(AgentIconColor::Violet),
                }),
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
        role: None,
        profile: Some(AgentProfileSummary {
            id: TabId::new(),
            name: "Reviewer".into(),
            icon: None,
            icon_color: None,
        }),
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
    assert!(!workspace.clear_detected_agent("bot").unwrap());
    assert_eq!(
        workspace.loose_tabs[0].layout.agent().unwrap().panel_id,
        panel_id
    );
    assert_eq!(workspace.session_ids(), ["bot"]);
}
