use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use freya::prelude::AccessibilityId;
use freya::terminal::TerminalError;
use marcterm_protocol::{AgentCatalog, AgentPanel, TabId, WorkspaceTab};
use rio_vt::event::ProgressReport;

use crate::ProgramIcon;
use crate::workspace::WorkspaceBackend;
use crate::workspace::state::{PanelNode, ProjectId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabRegistration {
    Pending,
    Registered,
}

#[derive(Clone, PartialEq)]
pub struct Tab {
    pub id: TabId,
    pub registration: TabRegistration,
    pub title: String,
    pub custom_title: Option<String>,
    pub panels: PanelNode,
    pub active_panel: AccessibilityId,
    pub last_output: Instant,
    pub(super) panel_progress: HashMap<AccessibilityId, ProgressReport>,
    /// Project this tab is filed under, `None` for loose tabs.
    pub project: Option<ProjectId>,
    /// The worktree this tab represents, `Some` pins the tab to its project.
    pub worktree: Option<PathBuf>,
    /// Name of the tab group this tab belongs to within its container.
    pub group: Option<String>,
}

impl Tab {
    pub(crate) fn workspace_tab(&self, backend: &WorkspaceBackend) -> Option<WorkspaceTab> {
        Some(WorkspaceTab {
            id: self.id,
            worktree: self.worktree.clone(),
            custom_title: self.custom_title.clone(),
            group: self.group.clone(),
            layout: self.panels.workspace_layout(backend)?,
            active_leaf: self
                .panels
                .leaves()
                .iter()
                .position(|id| *id == self.active_panel)
                .unwrap_or(0),
        })
    }

    pub fn new(
        cwd: Option<PathBuf>,
        project: Option<ProjectId>,
        worktree: Option<PathBuf>,
        backend: Rc<WorkspaceBackend>,
    ) -> Result<Self, TerminalError> {
        let (active_panel, root) = PanelNode::new_leaf(cwd, backend)?;
        Ok(Self::from_panels(
            TabId::new(),
            root,
            active_panel,
            None,
            project,
            worktree,
        ))
    }

    pub fn from_panels(
        id: TabId,
        panels: PanelNode,
        active_panel: AccessibilityId,
        custom_title: Option<String>,
        project: Option<ProjectId>,
        worktree: Option<PathBuf>,
    ) -> Self {
        Self {
            id,
            registration: TabRegistration::Pending,
            title: "Terminal".to_owned(),
            custom_title,
            panels,
            active_panel,
            last_output: Instant::now(),
            panel_progress: HashMap::new(),
            project,
            worktree,
            group: None,
        }
    }

    pub fn is_standalone_bot(&self) -> bool {
        self.worktree.is_none() && self.panels.agent().is_some_and(AgentPanel::is_profile_bot)
    }

    pub fn program_icon(&self) -> ProgramIcon {
        self.panels
            .handle(self.active_panel)
            .map(ProgramIcon::from_terminal)
            .unwrap_or_default()
    }

    pub fn panel_progress(&self, panel_id: AccessibilityId) -> Option<ProgressReport> {
        self.panel_progress.get(&panel_id).copied()
    }

    pub fn progress(&self) -> Option<ProgressReport> {
        self.panel_progress(self.active_panel)
            .or_else(|| self.panel_progress.values().next().copied())
    }

    pub fn display_title(&self) -> &str {
        self.display_title_with_catalog(None)
    }

    pub fn display_title_with_catalog<'a>(&'a self, catalog: Option<&'a AgentCatalog>) -> &'a str {
        match &self.custom_title {
            Some(t) if !t.is_empty() => t,
            _ => self
                .panels
                .agent()
                .filter(|agent| !agent.is_profile_bot())
                .map_or(&self.title, |agent| {
                    agent.display_title_with_catalog(catalog)
                }),
        }
    }

    /// Whether this tab belongs to `group` within `container`.
    pub(super) fn in_group(&self, container: Option<ProjectId>, group: &str) -> bool {
        self.project == container && self.group.as_deref() == Some(group)
    }

    pub fn activate_panel(&mut self, panel: AccessibilityId) {
        if self.active_panel != panel && self.panels.handle(panel).is_some() {
            self.active_panel = panel;
            self.update_title_from_active_panel();
        }
    }

    pub fn update_title_from_active_panel(&mut self) {
        if let Some(handle) = self.panels.handle(self.active_panel) {
            let terminal = handle.term();
            if !terminal.title.is_empty() {
                self.title = terminal.title.clone();
            }
        }
    }
}
