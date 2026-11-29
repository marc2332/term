use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::TabId;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct WorkspaceSessionInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub saved_at: u64,
    #[serde(default)]
    pub projects: Vec<PathBuf>,
}

impl WorkspaceSessionInfo {
    pub fn age_at(&self, now: SystemTime) -> Option<Duration> {
        (self.saved_at != 0).then(|| {
            now.duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .saturating_sub(Duration::from_secs(self.saved_at))
        })
    }
}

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

    fn leaf(&self, target: &str) -> Option<Self> {
        match self {
            Self::Leaf { session_id, .. } => (session_id == target).then(|| self.clone()),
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

impl WorkspaceLayout {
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
                let tab = self.take_tab(&tab_id).ok_or("Tab is no longer open")?;
                let tabs = self.tabs_mut(project.as_ref())?;
                let index = before
                    .as_ref()
                    .and_then(|id| tabs.iter().position(|tab| &tab.id == id))
                    .unwrap_or(tabs.len());
                tabs.insert(index, tab);
            }
            WorkspaceCommand::SetTabGroup { tab_id, group } => self.tab_mut(&tab_id)?.group = group,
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
                let replacement = WorkspacePanel::Leaf { cwd, session_id };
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
                let first_leaf = tab.layout.leaf(&first).ok_or("Panel is no longer open")?;
                let second_leaf = tab.layout.leaf(&second).ok_or("Panel is no longer open")?;
                tab.layout.swap(&first, &second, &first_leaf, &second_leaf);
            }
        }
        Ok(())
    }
}
