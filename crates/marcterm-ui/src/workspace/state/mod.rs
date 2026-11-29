mod panels;
mod reducer;
mod tabs;
mod workspace;

pub use crate::workspace::projects::{
    ArchiveWorktrees, Project, ProjectId, WorktreeEntry, WorktreeGroup,
};
pub use marcterm_protocol::TabId;
pub use panels::{Axis, PanelNode, PanelTask};
pub use reducer::AppAction;
pub use tabs::{Tab, TabRegistration};
pub(crate) use workspace::{PendingSplit, WorkspaceClient};

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use freya::prelude::{AccessibilityId, AccessibilityIdExt, Clipboard, spawn_in_window};
use freya::radio::{Radio, RadioChannel, RadioStation};
use freya::terminal::*;
use futures::FutureExt;
use rio_vt::event::ProgressState;

use crate::workspace::persistence::{ProjectPrefs, RecentProject};
use crate::workspace::terminal::events::PanelEvents;
use crate::workspace::{WorkspaceBackend, attach_terminal};
use marcterm_projects::{Branch, ProjectInfo, PullRequestStatus, Worktree};
use marcterm_protocol::{WorkspaceLayout, WorkspacePanel};

#[derive(Clone, PartialEq)]
pub enum Modal {
    AddProject,
    ConfirmCloseProject(ProjectId),
    ConfirmArchive {
        project: ProjectId,
        paths: Vec<PathBuf>,
        dirty: Vec<PathBuf>,
    },
}

#[derive(Clone, PartialEq)]
pub struct AppState {
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub projects: Vec<Project>,
    pub(crate) only_active_worktrees_by_default: bool,
    pub font_size: f32,
    pub font_family: Option<String>,
    pub modal: Option<Modal>,
    pub notice: Option<String>,
    /// Panels whose shell process ended on its own (not persisted).
    pub exited_panels: HashSet<AccessibilityId>,
    /// Per-project name filter for existing worktrees (not persisted).
    pub worktree_filters: HashMap<ProjectId, String>,
    /// Collapsed tab groups per container, `None` is the loose section.
    pub collapsed_tab_groups: HashSet<(Option<ProjectId>, String)>,
    /// Identifies this run in the sessions ring.
    pub workspace_open: bool,
    pub backend: Option<Rc<WorkspaceBackend>>,
}

impl AppState {
    pub fn new(font_size: f32, font_family: Option<String>) -> Self {
        Self {
            tabs: vec![],
            active_tab: 0,
            projects: vec![],
            only_active_worktrees_by_default: false,
            font_size,
            font_family,
            modal: None,
            notice: None,
            exited_panels: HashSet::new(),
            worktree_filters: HashMap::new(),
            collapsed_tab_groups: HashSet::new(),
            workspace_open: false,
            backend: None,
        }
    }

    pub fn project(&self, id: ProjectId) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn project_mut(&mut self, id: ProjectId) -> Option<&mut Project> {
        self.projects.iter_mut().find(|p| p.id == id)
    }

    pub fn toggle_project_collapsed(&mut self, id: ProjectId) {
        if let Some(project) = self.project_mut(id) {
            project.collapsed = !project.collapsed;
        }
    }

    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    pub fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// Register a project (idempotent by root), seeded with its main worktree.
    pub fn add_project(&mut self, info: ProjectInfo) -> ProjectId {
        if let Some(project) = self.projects.iter().find(|p| p.root == info.root) {
            return project.id;
        }
        let id = ProjectId::new();
        let mut main_seed = Worktree::placeholder(info.main.clone());
        main_seed.is_main = true;
        let prefs = ProjectPrefs::load_on(&info.root, self.backend.as_deref());
        self.projects.push(Project {
            id,
            name: info.name,
            root: info.root,
            main: info.main,
            worktrees: vec![main_seed],
            collapsed: false,
            filtering: false,
            branches: Vec::new(),
            pending_branches: HashSet::new(),
            branch_generation: 0,
            groups: prefs.groups,
            only_active_worktrees: self.only_active_worktrees_by_default,
            refresh_generation: 0,
        });
        id
    }

    pub fn toggle_filtering(&mut self, id: ProjectId) {
        if let Some(project) = self.project_mut(id) {
            project.filtering = !project.filtering;
            project.branch_generation = project.branch_generation.wrapping_add(1);
            if project.filtering {
                project.collapsed = false;
            } else {
                project.branches.clear();
                self.worktree_filters.remove(&id);
            }
        }
    }

    /// Move a project to another project's position in the sidebar.
    pub fn move_project(&mut self, dragged: ProjectId, target: ProjectId) {
        if dragged == target {
            return;
        }
        let Some(from) = self.projects.iter().position(|p| p.id == dragged) else {
            return;
        };
        let Some(to) = self.projects.iter().position(|p| p.id == target) else {
            return;
        };
        let project = self.projects.remove(from);
        self.projects.insert(to, project);
    }

    pub(crate) fn archivable_worktrees(
        &self,
        id: ProjectId,
        criteria: ArchiveWorktrees,
    ) -> Vec<(String, PathBuf)> {
        let Some(project) = self.project(id) else {
            return Vec::new();
        };
        let now = SystemTime::now();
        project
            .worktrees
            .iter()
            .filter(|worktree| {
                if worktree.is_main {
                    return false;
                }
                match criteria {
                    ArchiveWorktrees::Merged => worktree
                        .pull_request
                        .as_ref()
                        .is_some_and(|pr| pr.status == PullRequestStatus::Merged),
                    ArchiveWorktrees::Closed => {
                        worktree.pull_request.as_ref().is_some_and(|pull_request| {
                            pull_request.status == PullRequestStatus::Closed
                        })
                    }
                    ArchiveWorktrees::Inactive(duration)
                    | ArchiveWorktrees::InactiveClean(duration) => {
                        if matches!(criteria, ArchiveWorktrees::InactiveClean(_))
                            && !worktree.diff.is_some_and(|diff| diff.is_clean())
                        {
                            return false;
                        }

                        worktree.last_commit.is_some_and(|last_commit| {
                            now.duration_since(last_commit)
                                .is_ok_and(|age| age >= duration)
                        }) && !self.tabs.iter().any(|tab| {
                            tab.worktree.as_ref() == Some(&worktree.path)
                                && tab.last_output.elapsed() < duration
                        })
                    }
                }
            })
            .map(|worktree| (worktree.name.clone(), worktree.path.clone()))
            .collect()
    }

    /// A group name not yet taken according to `is_taken`.
    fn unique_group_name(is_taken: impl Fn(&str) -> bool) -> String {
        let mut name = "Group".to_string();
        let mut counter = 2;
        while is_taken(&name) {
            name = format!("Group {counter}");
            counter += 1;
        }
        name
    }

    /// Create a fresh tab group containing the tab, named uniquely in its container.
    pub fn create_tab_group(&mut self, id: TabId) {
        let Some(container) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.project)
        else {
            return;
        };
        let name = Self::unique_group_name(|name| {
            self.tabs.iter().any(|tab| tab.in_group(container, name))
        });
        self.set_tab_group(id, Some(name));
    }

    /// Move the tab into `group` within its container, `None` leaves any group.
    pub fn set_tab_group(&mut self, id: TabId, group: Option<String>) {
        if let Some(tab) = self.tab_mut(id) {
            tab.group = group;
        }
    }

    pub fn rename_tab_group(&mut self, container: Option<ProjectId>, old: &str, new: String) {
        if new.is_empty() || self.tabs.iter().any(|tab| tab.in_group(container, &new)) {
            return;
        }
        for tab in self.tabs.iter_mut().filter(|tab| tab.project == container) {
            if tab.group.as_deref() == Some(old) {
                tab.group = Some(new.clone());
            }
        }
        if self
            .collapsed_tab_groups
            .remove(&(container, old.to_string()))
        {
            self.collapsed_tab_groups.insert((container, new));
        }
    }

    pub fn toggle_tab_group(&mut self, container: Option<ProjectId>, name: &str) {
        let key = (container, name.to_string());
        if !self.collapsed_tab_groups.remove(&key) {
            self.collapsed_tab_groups.insert(key);
        }
    }

    /// File a tab into a group, right after its last member so the move animates.
    pub fn append_tab_to_group(
        &mut self,
        tab_id: TabId,
        container: Option<ProjectId>,
        group_name: &str,
    ) {
        let Some(from_index) = self.tabs.iter().position(|tab| tab.id == tab_id) else {
            return;
        };
        if self.tabs[from_index].worktree.is_some() {
            return;
        }
        let active_id = self.active_tab().map(|tab| tab.id);
        let mut tab = self.tabs.remove(from_index);
        tab.project = container;
        tab.group = Some(group_name.to_string());
        let insert_at = self
            .tabs
            .iter()
            .rposition(|other| other.in_group(container, group_name))
            .map_or(self.tabs.len(), |position| position + 1);
        self.tabs.insert(insert_at, tab);
        self.restore_active(active_id);
    }

    /// Move a whole tab group so its members sit right before the target tab.
    pub fn move_tab_group(&mut self, container: Option<ProjectId>, name: &str, target_id: TabId) {
        let Some(target) = self.tab(target_id) else {
            return;
        };
        let target_project = target.project;
        let clashes = target_project != container
            && self
                .tabs
                .iter()
                .any(|tab| tab.in_group(target_project, name));
        if target.in_group(container, name) || clashes {
            return;
        }
        let active_id = self.active_tab().map(|tab| tab.id);
        let (mut members, remaining): (Vec<Tab>, Vec<Tab>) = self
            .tabs
            .drain(..)
            .partition(|tab| tab.in_group(container, name));
        self.tabs = remaining;
        for member in &mut members {
            member.project = target_project;
        }
        let insert_at = self
            .tabs
            .iter()
            .position(|tab| tab.id == target_id)
            .unwrap_or(self.tabs.len());
        self.tabs.splice(insert_at..insert_at, members);
        if target_project != container
            && self
                .collapsed_tab_groups
                .remove(&(container, name.to_string()))
        {
            self.collapsed_tab_groups
                .insert((target_project, name.to_string()));
        }
        self.restore_active(active_id);
    }

    /// Delete a tab group, its members go back to the ungrouped list.
    pub fn dissolve_tab_group(&mut self, container: Option<ProjectId>, name: &str) {
        for tab in self.tabs.iter_mut() {
            if tab.in_group(container, name) {
                tab.group = None;
            }
        }
        self.collapsed_tab_groups
            .remove(&(container, name.to_string()));
    }

    /// Mutate a project's groups, dropping empty ones and persisting the result.
    fn update_groups(&mut self, id: ProjectId, mutate: impl FnOnce(&mut Project)) {
        let backend = self.backend.clone();
        if let Some(project) = self.project_mut(id) {
            mutate(project);
            project.groups.retain(|group| !group.worktrees.is_empty());
            ProjectPrefs::save_groups(&project.root, &project.groups, backend.as_deref());
        }
    }

    /// Create a fresh group containing `worktree` and persist it.
    pub fn create_worktree_group(&mut self, id: ProjectId, worktree: &str) {
        self.update_groups(id, |project| {
            project.ungroup_worktree(worktree);
            let name = Self::unique_group_name(|name| {
                project.groups.iter().any(|group| group.name == name)
            });
            project
                .groups
                .push(WorktreeGroup::new(name, worktree.to_string()));
        });
    }

    /// Move `worktree` into the group called `group_name`, leaving any previous one.
    pub fn add_worktree_to_group(&mut self, id: ProjectId, group_name: &str, worktree: &str) {
        self.update_groups(id, |project| {
            project.ungroup_worktree(worktree);
            if let Some(group) = project
                .groups
                .iter_mut()
                .find(|group| group.name == group_name)
            {
                group.worktrees.push(worktree.to_string());
            }
        });
    }

    /// Take `worktree` out of whatever group holds it.
    pub fn remove_worktree_from_group(&mut self, id: ProjectId, worktree: &str) {
        self.update_groups(id, |project| project.ungroup_worktree(worktree));
    }

    pub fn move_worktree_group_before(&mut self, id: ProjectId, dragged: &str, target: &str) {
        self.update_groups(id, |project| {
            let Some(from) = project
                .groups
                .iter()
                .position(|group| group.name == dragged)
            else {
                return;
            };
            let Some(to) = project.groups.iter().position(|group| group.name == target) else {
                return;
            };
            if from == to {
                return;
            }
            let group = project.groups.remove(from);
            let destination = if from < to { to - 1 } else { to };
            project.groups.insert(destination, group);
        });
    }

    /// Rename a group, ignoring empty or clashing names.
    pub fn rename_worktree_group(&mut self, id: ProjectId, old: &str, new: String) {
        self.update_groups(id, |project| {
            if new.is_empty() || project.groups.iter().any(|group| group.name == new) {
                return;
            }
            if let Some(group) = project.groups.iter_mut().find(|group| group.name == old) {
                group.name = new;
            }
        });
    }

    pub fn toggle_worktree_group(&mut self, id: ProjectId, name: &str) {
        self.update_groups(id, |project| {
            if let Some(group) = project.groups.iter_mut().find(|group| group.name == name) {
                group.collapsed = !group.collapsed;
            }
        });
    }

    /// Delete a group, its members go back to the ungrouped list.
    pub fn dissolve_worktree_group(&mut self, id: ProjectId, name: &str) {
        self.update_groups(id, |project| {
            project.groups.retain(|group| group.name != name);
        });
    }

    pub fn toggle_only_active_worktrees(&mut self, id: ProjectId) {
        if let Some(project) = self.project_mut(id) {
            project.only_active_worktrees = !project.only_active_worktrees;
        }
    }

    /// Close the project's worktree tabs with no output for over an hour.
    pub fn sleep_old_worktrees(&mut self, id: ProjectId) {
        self.retain_tabs(|tab| {
            tab.project != Some(id)
                || tab.worktree.is_none()
                || tab.last_output.elapsed() <= Duration::from_secs(3600)
        });
    }

    /// Close every tab open on the given worktree.
    pub fn close_tabs_in_worktree(&mut self, path: &Path) {
        self.retain_tabs(|t| t.worktree.as_deref() != Some(path));
    }

    pub fn branch_entries<'a>(&self, project: &'a Project) -> Vec<&'a Branch> {
        if !project.filtering {
            return Vec::new();
        }

        let filter = self
            .worktree_filters
            .get(&project.id)
            .map(|filter| filter.trim().to_lowercase())
            .unwrap_or_default();
        let checked_out: HashSet<_> = project
            .worktrees
            .iter()
            .filter_map(|worktree| worktree.branch.as_deref())
            .collect();

        project
            .branches
            .iter()
            .filter(|branch| {
                branch.worktree.is_none()
                    && !checked_out.contains(branch.name.as_str())
                    && (filter.is_empty() || branch.name.to_lowercase().contains(&filter))
            })
            .collect()
    }

    /// The project's existing worktrees and any tabs awaiting metadata refresh.
    pub fn worktree_entries(&self, project: &Project) -> Vec<WorktreeEntry> {
        let mut entries = Vec::new();
        self.visit_worktree_entries(project, |worktree, tab| {
            entries.push(WorktreeEntry {
                worktree: worktree.into_owned(),
                tab,
            });
        });
        entries
    }

    fn visit_worktree_entries(
        &self,
        project: &Project,
        mut visit: impl FnMut(Cow<'_, Worktree>, Option<TabId>),
    ) {
        let filter = self
            .worktree_filters
            .get(&project.id)
            .filter(|_| project.filtering)
            .map(|filter| filter.trim().to_lowercase())
            .unwrap_or_default();
        let hidden = |worktree: &Worktree| {
            !filter.is_empty()
                && !worktree.name.to_lowercase().contains(&filter)
                && !worktree
                    .branch
                    .as_ref()
                    .is_some_and(|branch| branch.to_lowercase().contains(&filter))
        };
        let project_tabs = self
            .tabs
            .iter()
            .filter(|tab| tab.project == Some(project.id));
        let mut open_paths = HashMap::new();
        for tab in project_tabs.clone() {
            if let Some(path) = tab.worktree.as_deref() {
                open_paths.entry(path).or_insert(tab.id);
            }
        }

        let mut known_paths = HashSet::new();
        for worktree in &project.worktrees {
            let tab = open_paths.get(worktree.path.as_path()).copied();
            if tab.is_some() {
                known_paths.insert(worktree.path.as_path());
            }
            if hidden(worktree) {
                continue;
            }
            if project.only_active_worktrees && !project.filtering && tab.is_none() {
                continue;
            }
            visit(Cow::Borrowed(worktree), tab);
        }
        for tab in project_tabs {
            if let Some(path) = &tab.worktree
                && !known_paths.contains(path.as_path())
            {
                let worktree = Worktree::placeholder(path.clone());
                if hidden(&worktree) {
                    continue;
                }
                visit(Cow::Owned(worktree), Some(tab.id));
            }
        }
    }

    /// Close a project and all of its tabs. Never touches the disk.
    pub fn remove_project(&mut self, id: ProjectId) {
        self.retain_tabs(|t| t.project != Some(id));
        self.projects.retain(|p| p.id != id);
        self.sync_worktree_interests();
    }

    /// Drop every tab failing `keep`, preserving the active tab when it survives.
    fn retain_tabs(&mut self, mut keep: impl FnMut(&Tab) -> bool) {
        let active_id = self.active_tab().map(|t| t.id);
        self.tabs.retain(|tab| keep(tab));
        self.restore_active(active_id);
    }

    fn restore_active(&mut self, active_id: Option<TabId>) {
        self.active_tab = active_id
            .and_then(|id| self.tabs.iter().position(|t| t.id == id))
            .unwrap_or_else(|| self.tabs.len().saturating_sub(1));
    }

    pub fn tab_for_worktree(&self, project: ProjectId, path: &Path) -> Option<&Tab> {
        self.tabs
            .iter()
            .find(|t| t.project == Some(project) && t.worktree.as_deref() == Some(path))
    }

    pub fn close_modal(&mut self) {
        self.modal = None;
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active_tab)
    }

    /// The active panel's working directory.
    pub fn active_cwd(&self) -> Option<PathBuf> {
        self.active_tab()
            .and_then(|tab| tab.panels.handle(tab.active_panel))
            .and_then(|handle| {
                handle.cwd().or_else(|| {
                    self.backend
                        .as_ref()
                        .and_then(|backend| backend.cwd(handle.id()))
                })
            })
    }

    /// New tab in the active tab's project (if any), inheriting its cwd.
    pub fn new_tab(&mut self) -> Result<(TabId, AccessibilityId, TerminalHandle), TerminalError> {
        let project = self.active_tab().and_then(|tab| tab.project);
        let cwd = self.active_cwd();
        self.new_tab_with(project, None, cwd)
    }

    pub fn new_tab_with(
        &mut self,
        project: Option<ProjectId>,
        worktree: Option<PathBuf>,
        cwd: Option<PathBuf>,
    ) -> Result<(TabId, AccessibilityId, TerminalHandle), TerminalError> {
        let backend = self.backend.clone().ok_or_else(|| {
            TerminalError::StartError("Connect to a server to open a terminal".into())
        })?;
        let cwd = cwd.or_else(|| worktree.clone());
        let tab = Tab::new(cwd, project, worktree, backend)?;
        let tab_id = tab.id;
        let panel_id = tab.active_panel;
        let handle = tab
            .panels
            .handle(panel_id)
            .cloned()
            .ok_or(TerminalError::Closed)?;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.workspace_open = true;
        Ok((tab_id, panel_id, handle))
    }

    pub fn close_active_tab(&mut self) {
        if let Some(id) = self.tabs.get(self.active_tab).map(|t| t.id) {
            self.close_tab_by_id(id);
        }
    }

    pub fn close_tab_by_id(&mut self, tab_id: TabId) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == tab_id) {
            for leaf in self.tabs[index].panels.leaves() {
                self.exited_panels.remove(&leaf);
            }
            self.tabs.remove(index);
            if index < self.active_tab {
                self.active_tab -= 1;
            } else if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len().saturating_sub(1);
            }
        }
    }

    pub fn rename_tab(&mut self, tab_id: TabId, name: String) {
        if let Some(tab) = self.tab_mut(tab_id) {
            if name.is_empty() {
                tab.custom_title = None;
            } else {
                tab.custom_title = Some(name);
            }
        }
    }

    pub fn switch_to_tab(&mut self, tab_id: TabId) {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
            self.workspace_open = true;
            self.active_tab = idx;
        }
    }

    /// Tab ids in sidebar order.
    pub fn display_order(&self) -> Vec<TabId> {
        let mut order = Vec::with_capacity(self.tabs.len());
        for project in &self.projects {
            self.visit_worktree_entries(project, |_, tab| order.extend(tab));
            order.extend(
                self.tabs
                    .iter()
                    .filter(|t| t.project == Some(project.id) && t.worktree.is_none())
                    .map(|t| t.id),
            );
        }
        order.extend(
            self.tabs
                .iter()
                .filter(|t| t.project.is_none())
                .map(|t| t.id),
        );
        order
    }

    fn is_cyclable(&self, tab_id: TabId) -> bool {
        let Some(tab) = self.tab(tab_id) else {
            return false;
        };
        tab.project
            .and_then(|id| self.project(id))
            .is_none_or(|p| !p.collapsed)
    }

    fn step_tab(&mut self, forward: bool) {
        let order = self.display_order();
        if order.is_empty() {
            return;
        }
        let current = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| order.iter().position(|id| *id == tab.id))
            .unwrap_or(0);
        let len = order.len();
        for step in 1..=len {
            let index = if forward {
                (current + step) % len
            } else {
                (current + len - step) % len
            };
            if self.is_cyclable(order[index]) {
                self.switch_to_tab(order[index]);
                return;
            }
        }
    }

    pub fn next_tab(&mut self) {
        self.step_tab(true);
    }

    /// Reorder `from` next to `to`, re-parenting plain tabs across groups.
    pub fn move_tab(&mut self, from_id: TabId, to_id: TabId) {
        if from_id == to_id {
            return;
        }
        let Some(from_idx) = self.tabs.iter().position(|t| t.id == from_id) else {
            return;
        };
        let Some(to_idx) = self.tabs.iter().position(|t| t.id == to_id) else {
            return;
        };
        let target_project = self.tabs[to_idx].project;
        if self.tabs[from_idx].project != target_project {
            if self.tabs[from_idx].worktree.is_some() {
                return;
            }
            self.tabs[from_idx].project = target_project;
        }
        if self.tabs[from_idx].worktree.is_none() {
            self.tabs[from_idx].group = self.tabs[to_idx].group.clone();
        }
        let active_id = self.tabs[self.active_tab].id;

        // Removing first shifts a later target down, landing the tab after it.
        let tab = self.tabs.remove(from_idx);
        self.tabs.insert(to_idx, tab);

        // Keep active_tab pointing at the same tab.
        if let Some(new_active) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active_tab = new_active;
        }
    }

    /// File a plain tab under `project`, or detach it with `None`.
    pub fn reparent_tab(&mut self, tab_id: TabId, project: Option<ProjectId>) {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        if self.tabs[idx].worktree.is_some() || self.tabs[idx].project == project {
            return;
        }
        let active_id = self.tabs[self.active_tab].id;
        let mut tab = self.tabs.remove(idx);
        tab.project = project;
        self.tabs.push(tab);
        if let Some(new_active) = self.tabs.iter().position(|t| t.id == active_id) {
            self.active_tab = new_active;
        }
    }

    pub fn prev_tab(&mut self) {
        self.step_tab(false);
    }

    pub fn split(
        &mut self,
        axis: Axis,
    ) -> Result<Option<(AccessibilityId, TerminalHandle)>, TerminalError> {
        let Some(tab) = self.active_tab() else {
            return Ok(None);
        };
        let current_handle = tab
            .panels
            .handle(tab.active_panel)
            .cloned()
            .ok_or(TerminalError::Closed)?;
        let backend = self.backend.clone().ok_or_else(|| {
            TerminalError::StartError("Connect to a server to split a terminal".into())
        })?;
        let target = backend.session_id(current_handle.id());
        let split_tab = tab.id;
        let cwd = self.active_cwd();
        let (new_id, new_leaf) = PanelNode::new_leaf(cwd, backend.clone())?;
        let new_handle = new_leaf
            .handle(new_id)
            .cloned()
            .ok_or(TerminalError::Closed)?;
        if let Some(target) = target {
            let mut pending = backend.pending_splits;
            pending.write().insert(
                new_handle.id(),
                PendingSplit {
                    tab_id: split_tab,
                    target,
                    vertical: matches!(axis, Axis::Vertical),
                },
            );
        }
        let tab = self.active_tab_mut().ok_or(TerminalError::Closed)?;
        let current = Box::new(PanelNode::Leaf(
            tab.active_panel,
            current_handle,
            tab.panels.panel_task(tab.active_panel),
        ));
        let split = match axis {
            Axis::Horizontal => PanelNode::Horizontal(current, Box::new(new_leaf)),
            Axis::Vertical => PanelNode::Vertical(current, Box::new(new_leaf)),
        };
        tab.panels.replace_leaf(tab.active_panel, split);
        tab.active_panel = new_id;
        Ok(Some((new_id, new_handle)))
    }

    pub fn close_active_panel(&mut self) {
        if let Some((tab_id, panel)) = self.active_tab().map(|tab| (tab.id, tab.active_panel)) {
            self.close_panel(tab_id, panel);
        }
    }

    pub fn close_panel(&mut self, tab_id: TabId, panel: AccessibilityId) {
        self.exited_panels.remove(&panel);
        if let Some(tab) = self.tab_mut(tab_id) {
            let Some(_) = tab.panels.handle(panel) else {
                return;
            };
            if tab.panels.leaf_handle().is_some() {
                return;
            }

            tab.panels.remove_leaf(panel);
            tab.panel_progress.remove(&panel);
            if let Some(panel) = tab.panels.leaves().into_iter().last() {
                tab.activate_panel(panel);
            }
        }
    }

    pub fn swap_panels(&mut self, tab_id: TabId, a: AccessibilityId, b: AccessibilityId) {
        if let Some(tab) = self.tab_mut(tab_id) {
            tab.panels.swap_leaves(a, b);
        }
    }

    pub fn navigate(&mut self, dir: NavDirection) {
        if let Some(tab) = self.active_tab_mut()
            && let Some(neighbour) = tab.panels.find_neighbour(tab.active_panel, dir)
        {
            tab.activate_panel(neighbour);
        }
    }

    pub fn increase_font_size(&mut self) {
        self.font_size = (self.font_size + 1.0).min(48.0);
    }

    pub fn decrease_font_size(&mut self) {
        self.font_size = (self.font_size - 1.0).max(6.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavDirection {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppChannel {
    Tabs,
}

impl RadioChannel<AppState> for AppChannel {}

/// Scope-independent handle to the app state, safe in detached tasks.
pub type AppStation = RadioStation<AppState, AppChannel>;

/// Scoped handle to the app state, re-rendering its component on change.
pub type AppRadio = Radio<AppState, AppChannel>;

impl AppState {
    fn watch_panel(
        mut station: AppStation,
        tab_id: TabId,
        panel_id: AccessibilityId,
        handle: TerminalHandle,
        backend: Option<Rc<WorkspaceBackend>>,
    ) -> Rc<PanelTask> {
        let cleanup_backend = backend.clone();
        let terminal_id = handle.id();
        let (handle, events) = PanelEvents::attach(handle, backend.is_none());
        let task = spawn_in_window(async move {
            loop {
                futures::select! {
                    event = events.recv().fuse() => {
                        if event.title.is_some() || event.progress.is_some() {
                            let mut state = station.write_channel(AppChannel::Tabs);
                            if let Some(tab) = state.tab_mut(tab_id) {
                                if let Some(title) = event.title
                                    && !title.is_empty()
                                    && tab.active_panel == panel_id
                                {
                                    tab.title = title;
                                }
                                if let Some(progress) = event.progress {
                                    if progress.state == ProgressState::Remove {
                                        tab.panel_progress.remove(&panel_id);
                                    } else {
                                        tab.panel_progress.insert(panel_id, progress);
                                    }
                                }
                            }
                        }
                        if let Some(text) = event.clipboard {
                            Clipboard::set_text_deferred(text);
                        }
                    }
                    _ = async {
                        if backend.is_some() { async_io::Timer::after(Duration::from_secs(1)).await; }
                        else { handle.output_received().await; }
                    }.fuse() => {
                        if let Some(backend) = &backend {
                            if let Some(instant) = backend.activity.borrow().get(&terminal_id).copied() {
                                let changed = station
                                    .peek()
                                    .tab(tab_id)
                                    .is_some_and(|tab| instant > tab.last_output);

                                if changed {
                                    let mut state = station.write_channel(AppChannel::Tabs);
                                    if let Some(tab) = state.tab_mut(tab_id) {
                                        tab.last_output = instant;
                                    }
                                }
                            }
                            continue;
                        }
                        let stale = station.peek().tab(tab_id).is_some_and(|tab| {
                            tab.last_output.elapsed() > Duration::from_secs(60)
                        });
                        if stale {
                            let mut state = station.write_channel(AppChannel::Tabs);
                            if let Some(tab) = state.tab_mut(tab_id) {
                                tab.last_output = Instant::now();
                            }
                        }
                    }
                    _ = handle.closed().fuse() => {
                        let mut state = station.write_channel(AppChannel::Tabs);
                        state.exited_panels.insert(panel_id);
                        if let Some(tab) = state.tab_mut(tab_id) {
                            tab.panel_progress.remove(&panel_id);
                        }
                        break;
                    }
                }
            }
        });
        Rc::new(PanelTask::new(task, cleanup_backend, terminal_id))
    }

    fn wire_panel(
        station: AppStation,
        state: &mut AppState,
        tab_id: TabId,
        panel_id: AccessibilityId,
        handle: TerminalHandle,
    ) {
        let task = Self::watch_panel(station, tab_id, panel_id, handle, state.backend.clone());
        if let Some(tab) = state.tab_mut(tab_id) {
            tab.panels.set_task(panel_id, task);
        }
    }

    fn wire_tab(
        mut station: AppStation,
        new_tab: impl FnOnce(
            &mut AppState,
        ) -> Result<(TabId, AccessibilityId, TerminalHandle), TerminalError>,
    ) {
        let mut state = station.write_channel(AppChannel::Tabs);
        match new_tab(&mut state) {
            Ok((tab_id, panel_id, handle)) => {
                Self::wire_panel(station, &mut state, tab_id, panel_id, handle)
            }
            Err(error) => state.notice = Some(error.to_string()),
        }
    }

    /// Create a tab and wire its panel watcher.
    pub fn create_tab(
        station: AppStation,
        project: Option<ProjectId>,
        worktree: Option<PathBuf>,
        cwd: Option<PathBuf>,
    ) {
        Self::wire_tab(station, |state| state.new_tab_with(project, worktree, cwd));
    }

    /// Context-aware new tab plus its panel watcher.
    pub fn create_context_tab(station: AppStation) {
        Self::wire_tab(station, AppState::new_tab);
    }

    /// Split the active panel and wire the new panel's watcher.
    pub fn split_active_panel(mut station: AppStation, axis: Axis) {
        let mut state = station.write_channel(AppChannel::Tabs);
        match state.split(axis) {
            Ok(Some((panel_id, handle))) => {
                if let Some(tab_id) = state.active_tab().map(|tab| tab.id) {
                    Self::wire_panel(station, &mut state, tab_id, panel_id, handle);
                }
            }
            Ok(None) => {}
            Err(error) => state.notice = Some(error.to_string()),
        }
    }

    /// New plain tab in `project`, or a loose one when `None`.
    pub fn create_plain_tab(station: AppStation, project: Option<ProjectId>) {
        let cwd = {
            let state = station.peek();
            match project {
                Some(id) => state
                    .active_tab()
                    .filter(|t| t.project == Some(id))
                    .and_then(|t| t.panels.handle(t.active_panel))
                    .and_then(|handle| {
                        handle.cwd().or_else(|| {
                            state
                                .backend
                                .as_ref()
                                .and_then(|backend| backend.cwd(handle.id()))
                        })
                    })
                    .or_else(|| state.project(id).map(|p| p.main.clone())),
                None => state.active_cwd(),
            }
        };
        Self::create_tab(station, project, None, cwd);
    }

    /// Open (or switch to) a project and refresh its worktrees.
    pub fn open_project(mut station: AppStation, info: ProjectInfo) {
        RecentProject::touch(&info.root);
        let main = info.main.clone();
        let (project_id, existing_tab) = {
            let mut state = station.write_channel(AppChannel::Tabs);
            state.workspace_open = true;
            let id = state.add_project(info);
            state.sync_worktree_interests();
            let tab = state
                .tabs
                .iter()
                .find(|t| t.project == Some(id))
                .map(|t| t.id);
            (id, tab)
        };
        match existing_tab {
            Some(tab_id) => station
                .write_channel(AppChannel::Tabs)
                .switch_to_tab(tab_id),
            None => Self::create_tab(station, Some(project_id), Some(main), None),
        }
        Self::refresh_worktrees(station, project_id);
    }

    fn shared_panels(
        station: AppStation,
        tab_id: TabId,
        layout: &WorkspacePanel,
        backend: Rc<WorkspaceBackend>,
        existing: &HashMap<String, PanelNode>,
    ) -> Result<PanelNode, TerminalError> {
        match layout {
            WorkspacePanel::Leaf { cwd, session_id } => {
                if let Some(leaf) = existing.get(session_id) {
                    return Ok(leaf.clone());
                }
                let handle = attach_terminal(backend.clone(), cwd.clone(), session_id.clone())?;
                let panel_id = AccessibilityId::new_unique();
                let task =
                    Self::watch_panel(station, tab_id, panel_id, handle.clone(), Some(backend));
                Ok(PanelNode::Leaf(panel_id, handle, Some(task)))
            }
            WorkspacePanel::Horizontal(first, second) => Ok(PanelNode::Horizontal(
                Box::new(Self::shared_panels(
                    station,
                    tab_id,
                    first,
                    backend.clone(),
                    existing,
                )?),
                Box::new(Self::shared_panels(
                    station, tab_id, second, backend, existing,
                )?),
            )),
            WorkspacePanel::Vertical(first, second) => Ok(PanelNode::Vertical(
                Box::new(Self::shared_panels(
                    station,
                    tab_id,
                    first,
                    backend.clone(),
                    existing,
                )?),
                Box::new(Self::shared_panels(
                    station, tab_id, second, backend, existing,
                )?),
            )),
        }
    }

    pub(crate) fn apply_shared_layout(
        radio: &mut Radio<Self, AppChannel>,
        station: AppStation,
        saved: &WorkspaceLayout,
        projects: Vec<ProjectInfo>,
    ) -> Result<(), String> {
        let backend = radio.read().backend.clone().ok_or("No server connection")?;
        {
            let mut state = radio.write_silently();
            for project in projects {
                if !state
                    .projects
                    .iter()
                    .any(|existing| existing.root == project.root)
                {
                    state.add_project(project);
                }
            }
        }
        let (tabs, previous_active) = {
            let state = radio.read();
            let previous_active = state.active_tab().map(|tab| (tab.id, tab.active_panel));
            let mut existing = HashMap::new();
            for tab in &state.tabs {
                tab.panels.visit_leaves(&mut |leaf, _, handle| {
                    if let Some(session_id) = backend.session_id(handle.id()) {
                        existing.insert(session_id, leaf.clone());
                    }
                });
            }
            let mut tabs = Vec::new();
            for (saved_tab, project) in saved
                .projects
                .iter()
                .flat_map(|project| {
                    let project_id = state
                        .projects
                        .iter()
                        .find(|existing| existing.root == project.root)
                        .map(|project| project.id);
                    project.tabs.iter().map(move |tab| (tab, project_id))
                })
                .chain(saved.loose_tabs.iter().map(|tab| (tab, None)))
            {
                let tab_id = saved_tab.id;
                let previous = state.tab(tab_id);
                let pending = backend
                    .pending_splits
                    .peek()
                    .values()
                    .any(|split| split.tab_id == tab_id);
                let panels = if let Some(previous) = previous.filter(|_| pending) {
                    previous.panels.clone()
                } else {
                    Self::shared_panels(
                        station,
                        tab_id,
                        &saved_tab.layout,
                        backend.clone(),
                        &existing,
                    )
                    .map_err(|error| error.to_string())?
                };
                let active_panel = previous
                    .map(|tab| tab.active_panel)
                    .filter(|id| panels.contains(*id))
                    .or_else(|| panels.leaves().first().copied())
                    .ok_or("Shared tab has no panels")?;
                let mut panel_progress = previous
                    .map(|tab| tab.panel_progress.clone())
                    .unwrap_or_default();
                panel_progress.retain(|panel, _| panels.contains(*panel));
                let mut tab = Tab {
                    id: tab_id,
                    registration: TabRegistration::Registered,
                    title: previous
                        .map(|tab| tab.title.clone())
                        .unwrap_or_else(|| "Terminal".to_owned()),
                    custom_title: saved_tab.custom_title.clone(),
                    panel_progress,
                    panels,
                    active_panel,
                    last_output: previous
                        .map(|tab| tab.last_output)
                        .unwrap_or_else(Instant::now),
                    project,
                    worktree: saved_tab.worktree.clone(),
                    group: saved_tab.group.clone(),
                };
                tab.update_title_from_active_panel();
                tabs.push(tab);
            }
            let pending = state
                .tabs
                .iter()
                .filter(|tab| {
                    tab.registration == TabRegistration::Pending
                        && !tabs.iter().any(|existing| existing.id == tab.id)
                })
                .filter(|tab| {
                    tab.project.is_none_or(|id| {
                        state.project(id).is_some_and(|project| {
                            saved
                                .projects
                                .iter()
                                .any(|saved| saved.root == project.root)
                        })
                    })
                })
                .cloned()
                .collect::<Vec<_>>();
            tabs.extend(pending);
            (tabs, previous_active)
        };
        let projects_to_resort = {
            let mut state = radio.write_silently();
            let terminals = |tabs: &[Tab]| {
                let mut terminals = HashSet::new();
                for tab in tabs {
                    tab.panels.visit_leaves(&mut |_, _, handle| {
                        terminals.insert(handle.id());
                    });
                }
                terminals
            };
            let terminals_changed = terminals(&state.tabs) != terminals(&tabs);
            state.active_tab = previous_active
                .and_then(|(id, _)| tabs.iter().position(|tab| tab.id == id))
                .unwrap_or_else(|| state.active_tab.min(tabs.len().saturating_sub(1)));
            state.tabs = tabs;
            state.workspace_open = true;
            state.projects.retain(|project| {
                saved
                    .projects
                    .iter()
                    .any(|saved| saved.root == project.root)
            });
            state.projects.sort_by_key(|project| {
                saved
                    .projects
                    .iter()
                    .position(|saved| saved.root == project.root)
            });
            state.sync_worktree_interests();
            state
                .projects
                .iter()
                .filter(|project| terminals_changed && project.refresh_generation != 0)
                .map(|project| project.id)
                .collect::<Vec<_>>()
        };
        for project_id in projects_to_resort {
            Self::refresh_worktrees(station, project_id);
        }
        Ok(())
    }
}
