use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{AgentActivity, AgentPanel, AgentRole, AgentTarget, TabId};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct WorkspaceLayout {
    #[serde(default)]
    pub started_at: u64,
    #[serde(default)]
    pub saved_at: u64,
    #[serde(default)]
    pub active_tab: usize,
    #[serde(default)]
    pub projects: Vec<WorkspaceProject>,
    #[serde(default)]
    pub loose_tabs: Vec<WorkspaceTab>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct WorkspaceProject {
    pub root: PathBuf,
    #[serde(default)]
    pub tabs: Vec<WorkspaceTab>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct WorkspaceTab {
    #[serde(
        default,
        alias = "shared_id",
        deserialize_with = "TabId::deserialize_or_new"
    )]
    pub id: TabId,
    pub worktree: Option<PathBuf>,
    pub custom_title: Option<String>,
    pub group: Option<String>,
    pub layout: WorkspacePanel,
    #[serde(default)]
    pub active_leaf: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub enum WorkspacePanel {
    Leaf {
        cwd: Option<PathBuf>,
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<AgentPanel>,
    },
    Horizontal(Box<Self>, Box<Self>),
    Vertical(Box<Self>, Box<Self>),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum WorkspaceCommand {
    OpenProject {
        root: PathBuf,
    },
    CloseProject {
        root: PathBuf,
    },
    MoveProject {
        root: PathBuf,
        before: PathBuf,
    },
    OpenTab {
        project: Option<PathBuf>,
        tab: WorkspaceTab,
    },
    CloseTab {
        tab_id: TabId,
    },
    RenameTab {
        tab_id: TabId,
        title: Option<String>,
    },
    MoveTab {
        tab_id: TabId,
        project: Option<PathBuf>,
        before: Option<TabId>,
    },
    SetTabGroup {
        tab_id: TabId,
        group: Option<String>,
    },
    RenameTabGroup {
        project: Option<PathBuf>,
        name: String,
        new_name: Option<String>,
    },
    SplitPanel {
        tab_id: TabId,
        target: String,
        session_id: String,
        cwd: Option<PathBuf>,
        vertical: bool,
    },
    ClosePanel {
        tab_id: TabId,
        session_id: String,
    },
    SwapPanels {
        tab_id: TabId,
        first: String,
        second: String,
    },
}

impl WorkspacePanel {
    pub fn session_ids(&self, ids: &mut Vec<String>) {
        match self {
            Self::Leaf { session_id, .. } => ids.push(session_id.clone()),
            Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                first.session_ids(ids);
                second.session_ids(ids);
            }
        }
    }

    pub fn agent(&self) -> Option<&AgentPanel> {
        match self {
            Self::Leaf { agent, .. } => agent.as_ref(),
            _ => None,
        }
    }

    pub fn agents(&self) -> impl Iterator<Item = &AgentPanel> {
        let mut pending = vec![self];
        std::iter::from_fn(move || {
            while let Some(panel) = pending.pop() {
                match panel {
                    Self::Leaf {
                        agent: Some(agent), ..
                    } => return Some(agent),
                    Self::Leaf { .. } => {}
                    Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                        pending.push(second);
                        pending.push(first);
                    }
                }
            }
            None
        })
    }

    fn agent_slot_mut(&mut self, terminal: &str) -> Option<&mut Option<AgentPanel>> {
        match self {
            Self::Leaf {
                session_id, agent, ..
            } if session_id == terminal => Some(agent),
            Self::Horizontal(first, second) | Self::Vertical(first, second) => first
                .agent_slot_mut(terminal)
                .or_else(|| second.agent_slot_mut(terminal)),
            _ => None,
        }
    }

    fn split(&mut self, target: &str, replacement: &Self, vertical: bool) -> bool {
        match self {
            Self::Leaf { session_id, .. } if session_id == target => {
                let previous = Box::new(self.clone());
                *self = if vertical {
                    Self::Vertical(previous, Box::new(replacement.clone()))
                } else {
                    Self::Horizontal(previous, Box::new(replacement.clone()))
                };
                true
            }
            Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                first.split(target, replacement, vertical)
                    || second.split(target, replacement, vertical)
            }
            _ => false,
        }
    }

    fn remove(self, target: &str) -> Option<Self> {
        match self {
            Self::Leaf { ref session_id, .. } => (session_id != target).then_some(self),
            Self::Horizontal(first, second) => {
                match (first.remove(target), second.remove(target)) {
                    (Some(first), Some(second)) => {
                        Some(Self::Horizontal(Box::new(first), Box::new(second)))
                    }
                    (first, second) => first.or(second),
                }
            }
            Self::Vertical(first, second) => match (first.remove(target), second.remove(target)) {
                (Some(first), Some(second)) => {
                    Some(Self::Vertical(Box::new(first), Box::new(second)))
                }
                (first, second) => first.or(second),
            },
        }
    }

    fn leaf(&self, target: &str) -> Option<&Self> {
        match self {
            Self::Leaf { session_id, .. } => (session_id == target).then_some(self),
            Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                first.leaf(target).or_else(|| second.leaf(target))
            }
        }
    }

    fn swap(&mut self, first_id: &str, second_id: &str, first_leaf: &Self, second_leaf: &Self) {
        match self {
            Self::Leaf { session_id, .. } if session_id == first_id => *self = second_leaf.clone(),
            Self::Leaf { session_id, .. } if session_id == second_id => *self = first_leaf.clone(),
            Self::Horizontal(first, second) | Self::Vertical(first, second) => {
                first.swap(first_id, second_id, first_leaf, second_leaf);
                second.swap(first_id, second_id, first_leaf, second_leaf);
            }
            _ => {}
        }
    }
}

impl WorkspaceTab {
    pub fn is_standalone_agent(&self) -> bool {
        self.worktree.is_none() && self.layout.agent().is_some_and(AgentPanel::is_profile_bot)
    }
}

impl WorkspaceLayout {
    pub fn has_agent_panel(&self, panel_id: TabId) -> bool {
        self.loose_tabs
            .iter()
            .chain(self.projects.iter().flat_map(|project| &project.tabs))
            .any(|tab| tab.layout.agents().any(|agent| agent.panel_id == panel_id))
    }

    pub fn publish_agent(
        &mut self,
        target: &AgentTarget,
        agent: AgentPanel,
        cwd: PathBuf,
        session_id: String,
    ) -> Result<(), String> {
        if self.has_agent_panel(agent.panel_id) {
            return Err("Bot panel already exists".into());
        }
        let panel_id = agent.panel_id;
        let leaf = WorkspacePanel::Leaf {
            cwd: Some(cwd),
            session_id,
            agent: Some(agent),
        };
        match target {
            AgentTarget::Standalone => self.loose_tabs.push(WorkspaceTab {
                id: panel_id,
                worktree: None,
                custom_title: None,
                group: None,
                layout: leaf,
                active_leaf: 0,
            }),
            AgentTarget::WorktreeSplit {
                project,
                worktree,
                target_session_id,
                vertical,
            } => {
                let tab = self
                    .tabs_mut(Some(project))?
                    .iter_mut()
                    .find(|tab| tab.worktree.as_ref() == Some(worktree))
                    .ok_or("Worktree is no longer open")?;
                if !tab.layout.split(target_session_id, &leaf, *vertical) {
                    return Err("Source panel is no longer open".into());
                }
            }
        }
        Ok(())
    }

    pub fn terminal_location(&self, session_id: &str) -> Option<(Option<&PathBuf>, &WorkspaceTab)> {
        self.projects
            .iter()
            .flat_map(|project| project.tabs.iter().map(|tab| (Some(&project.root), tab)))
            .chain(self.loose_tabs.iter().map(|tab| (None, tab)))
            .find(|(_, tab)| tab.layout.leaf(session_id).is_some())
    }

    pub fn set_agent_identity(
        &mut self,
        terminal: &str,
        title: Option<String>,
        role: Option<Option<AgentRole>>,
    ) -> Result<bool, String> {
        if title
            .as_deref()
            .is_some_and(|title| !AgentPanel::valid_title(title))
        {
            return Err("Use a single-line panel title of 1 to 72 characters".into());
        }
        let slot = self.agent_slot_mut(terminal)?;
        if slot.is_none() && title.is_none() && role.flatten().is_none() {
            return Ok(false);
        }
        let title = title.as_deref().map(str::trim);
        let agent = slot.get_or_insert_with(|| AgentPanel {
            panel_id: TabId::new(),
            profile: None,
            role: None,
            title: None,
            activity: None,
        });
        let role = role.unwrap_or(agent.role);
        if title.is_none_or(|title| agent.title.as_deref() == Some(title)) && agent.role == role {
            return Ok(false);
        }
        if let Some(title) = title {
            agent.title = Some(title.to_owned());
        }
        agent.role = role;
        Ok(true)
    }

    pub fn set_agent_activity(
        &mut self,
        terminal: &str,
        activity: AgentActivity,
    ) -> Result<bool, String> {
        let Some(agent) = self.agent_slot_mut(terminal)?.as_mut() else {
            return Ok(false);
        };
        if agent.activity == Some(activity) {
            return Ok(false);
        }
        agent.activity = Some(activity);
        Ok(true)
    }

    pub fn clear_detected_agent(&mut self, terminal: &str) -> Result<bool, String> {
        let slot = self.agent_slot_mut(terminal)?;
        if slot.as_ref().is_some_and(|agent| !agent.is_profile_bot()) {
            *slot = None;
            return Ok(true);
        }
        Ok(false)
    }

    fn agent_slot_mut(&mut self, terminal: &str) -> Result<&mut Option<AgentPanel>, String> {
        self.loose_tabs
            .iter_mut()
            .chain(
                self.projects
                    .iter_mut()
                    .flat_map(|project| &mut project.tabs),
            )
            .find_map(|tab| tab.layout.agent_slot_mut(terminal))
            .ok_or_else(|| "Terminal panel is not in the layout".into())
    }

    pub fn move_panel_to_worktree(
        &mut self,
        session_id: &str,
        project: &PathBuf,
        worktree: PathBuf,
    ) -> Result<(), String> {
        let (original_project, source) = self
            .terminal_location(session_id)
            .ok_or("Terminal panel is not in the layout")?;
        if original_project.is_some_and(|root| root != project) {
            return Err("Terminal panel belongs to a different project".into());
        }
        if source.worktree.as_ref() == Some(&worktree) {
            return Err("Terminal panel is already in this worktree".into());
        }
        let source_id = source.id;
        let leaf = source
            .layout
            .leaf(session_id)
            .cloned()
            .ok_or("Terminal panel is not in the layout")?;
        self.tabs_mut(Some(project))?;
        self.apply(WorkspaceCommand::ClosePanel {
            tab_id: source_id,
            session_id: session_id.to_owned(),
        })?;

        let tabs = self.tabs_mut(Some(project))?;
        if let Some(tab) = tabs
            .iter_mut()
            .find(|tab| tab.worktree.as_ref() == Some(&worktree))
        {
            let current = std::mem::replace(&mut tab.layout, leaf.clone());
            tab.layout = WorkspacePanel::Horizontal(Box::new(current), Box::new(leaf));
        } else {
            tabs.push(WorkspaceTab {
                id: TabId::new(),
                worktree: Some(worktree),
                custom_title: None,
                group: None,
                layout: leaf,
                active_leaf: 0,
            });
        }
        Ok(())
    }

    pub fn session_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for tab in self
            .loose_tabs
            .iter()
            .chain(self.projects.iter().flat_map(|project| &project.tabs))
        {
            tab.layout.session_ids(&mut ids);
        }
        ids
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut tabs = HashSet::new();
        let mut projects = HashSet::new();
        let mut agent_ids = HashSet::new();
        for project in &self.projects {
            if !project.root.is_absolute() || !projects.insert(&project.root) {
                return Err("Invalid or duplicate project root".into());
            }
        }
        for tab in self
            .loose_tabs
            .iter()
            .chain(self.projects.iter().flat_map(|project| &project.tabs))
        {
            if !tabs.insert(tab.id) {
                return Err("Invalid or duplicate tab ID".into());
            }
            for agent in tab.layout.agents() {
                if !agent_ids.insert(agent.panel_id)
                    || agent.profile.as_ref().is_some_and(|profile| {
                        profile.name.trim().is_empty()
                            || profile.name.len() > 128
                            || profile.name.chars().any(char::is_control)
                    })
                    || agent
                        .title
                        .as_deref()
                        .is_some_and(|title| !AgentPanel::valid_title(title))
                {
                    return Err("Invalid or duplicate bot panel".into());
                }
            }
        }
        for tab in &self.loose_tabs {
            if tab.layout.agents().any(AgentPanel::is_profile_bot)
                && (!tab.is_standalone_agent() || tab.group.is_some())
            {
                return Err("Standalone bots must be ungrouped single panels".into());
            }
        }
        let ids = self.session_ids();
        let mut unique = HashSet::new();
        if ids
            .iter()
            .any(|id| id.is_empty() || id.len() > 128 || !unique.insert(id))
        {
            return Err("Invalid or duplicate terminal session ID".into());
        }
        Ok(())
    }

    fn tabs_mut(&mut self, project: Option<&PathBuf>) -> Result<&mut Vec<WorkspaceTab>, String> {
        match project {
            Some(root) => self
                .projects
                .iter_mut()
                .find(|project| &project.root == root)
                .map(|project| &mut project.tabs)
                .ok_or_else(|| "Project is no longer open".into()),
            None => Ok(&mut self.loose_tabs),
        }
    }

    fn tab_mut(&mut self, id: &TabId) -> Result<&mut WorkspaceTab, String> {
        self.loose_tabs
            .iter_mut()
            .chain(
                self.projects
                    .iter_mut()
                    .flat_map(|project| &mut project.tabs),
            )
            .find(|tab| tab.id == *id)
            .ok_or_else(|| "Tab is no longer open".into())
    }

    fn take_tab(&mut self, id: &TabId) -> Option<WorkspaceTab> {
        for tabs in std::iter::once(&mut self.loose_tabs)
            .chain(self.projects.iter_mut().map(|project| &mut project.tabs))
        {
            if let Some(index) = tabs.iter().position(|tab| tab.id == *id) {
                return Some(tabs.remove(index));
            }
        }
        None
    }

    pub fn apply(&mut self, command: WorkspaceCommand) -> Result<(), String> {
        match command {
            WorkspaceCommand::OpenProject { root } => {
                if !self.projects.iter().any(|project| project.root == root) {
                    self.projects.push(WorkspaceProject {
                        root,
                        tabs: Vec::new(),
                    });
                }
            }
            WorkspaceCommand::CloseProject { root } => {
                self.projects.retain(|project| project.root != root)
            }
            WorkspaceCommand::MoveProject { root, before } => {
                if root == before {
                    return Ok(());
                }
                let target = self
                    .projects
                    .iter()
                    .position(|project| project.root == before)
                    .ok_or("Target project is no longer open")?;
                let index = self
                    .projects
                    .iter()
                    .position(|project| project.root == root)
                    .ok_or("Project is no longer open")?;
                let project = self.projects.remove(index);
                self.projects
                    .insert(if index < target { target - 1 } else { target }, project);
            }
            WorkspaceCommand::OpenTab { project, tab } => {
                if self.tab_mut(&tab.id).is_ok() {
                    return Ok(());
                }
                if let Some(root) = &project
                    && !self.projects.iter().any(|project| &project.root == root)
                {
                    self.projects.push(WorkspaceProject {
                        root: root.clone(),
                        tabs: Vec::new(),
                    });
                }
                self.tabs_mut(project.as_ref())?.push(tab);
            }
            WorkspaceCommand::CloseTab { tab_id } => {
                self.take_tab(&tab_id);
            }
            WorkspaceCommand::RenameTab { tab_id, title } => {
                self.tab_mut(&tab_id)?.custom_title = title
            }
            WorkspaceCommand::MoveTab {
                tab_id,
                project,
                before,
            } => {
                self.tabs_mut(project.as_ref())?;
                if self.tab_mut(&tab_id)?.is_standalone_agent() {
                    return Err("Standalone bots cannot be moved".into());
                }
                let tab = self.take_tab(&tab_id).ok_or("Tab is no longer open")?;
                let tabs = self.tabs_mut(project.as_ref())?;
                let index = before
                    .as_ref()
                    .and_then(|id| tabs.iter().position(|tab| &tab.id == id))
                    .unwrap_or(tabs.len());
                tabs.insert(index, tab);
            }
            WorkspaceCommand::SetTabGroup { tab_id, group } => {
                let tab = self.tab_mut(&tab_id)?;
                if tab.is_standalone_agent() && group.is_some() {
                    return Err("Standalone bots cannot be grouped".into());
                }
                tab.group = group;
            }
            WorkspaceCommand::RenameTabGroup {
                project,
                name,
                new_name,
            } => {
                for tab in self.tabs_mut(project.as_ref())? {
                    if tab.group.as_deref() == Some(&name) {
                        tab.group = new_name.clone();
                    }
                }
            }
            WorkspaceCommand::SplitPanel {
                tab_id,
                target,
                session_id,
                cwd,
                vertical,
            } => {
                let tab = self.tab_mut(&tab_id)?;
                if tab.is_standalone_agent() {
                    return Err("Standalone bots cannot be split".into());
                }
                let replacement = WorkspacePanel::Leaf {
                    cwd,
                    session_id,
                    agent: None,
                };
                if !tab.layout.split(&target, &replacement, vertical) {
                    return Err("Panel is no longer open".into());
                }
            }
            WorkspaceCommand::ClosePanel { tab_id, session_id } => {
                let tab = self.tab_mut(&tab_id)?;
                if let Some(layout) = tab.layout.clone().remove(&session_id) {
                    tab.layout = layout;
                } else {
                    self.take_tab(&tab_id);
                }
            }
            WorkspaceCommand::SwapPanels {
                tab_id,
                first,
                second,
            } => {
                let tab = self.tab_mut(&tab_id)?;
                let first_leaf = tab
                    .layout
                    .leaf(&first)
                    .cloned()
                    .ok_or("Panel is no longer open")?;
                let second_leaf = tab
                    .layout
                    .leaf(&second)
                    .cloned()
                    .ok_or("Panel is no longer open")?;
                tab.layout.swap(&first, &second, &first_leaf, &second_leaf);
            }
        }
        Ok(())
    }
}
