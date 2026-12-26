use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::radio::*;
use freya::router::RouterContext;
use freya_gestures::LongPress;
use freya_page::Page;
use marcterm_protocol::{AgentCatalog, AgentPanel};
use marcterm_ui::remote::ClientContext;
use marcterm_ui::state::{
    AppAction, AppChannel, AppState, BotState, ProjectId, Tab, TabId, WorktreeEntry,
};
use marcterm_ui::{BotIcon, WorkspaceRow};

use crate::shell::{
    action_content, navigation_bar::NavDestination, routes::Route, top_bar::TopBar,
};

#[derive(PartialEq)]
pub(in crate::shell) struct SessionTree;

impl Component for SessionTree {
    fn render(&self) -> impl IntoElement {
        let client = use_hook(ClientContext::get);
        let radio = use_radio(AppChannel::Tabs);
        let bots = use_radio(AppChannel::Bots);
        let station = use_radio_station();
        use_side_effect(move || BotState::refresh_catalog(station));
        let rows = use_memo(move || {
            let state = radio.read();
            let bots = bots.read();
            SessionRow::list(
                &state,
                bots.bots
                    .catalog
                    .as_ref()
                    .and_then(|result| result.as_ref().ok()),
            )
        });

        let on_session_menu = move |_| {
            let on_press = move |_| {
                let router = RouterContext::get();
                while router.current::<Route>().workspace() && router.can_go_back() {
                    router.go_back();
                }
                if router.current::<Route>() != Route::Devices {
                    router.replace(Route::Devices);
                }
            };

            ContextMenu::open(
                Menu::new().child(
                    MenuItem::new()
                        .on_press(on_press)
                        .child(action_content(lucide::log_out(), "Back to devices")),
                ),
            );
        };

        let on_new_terminal = move |_| {
            RouterContext::get().push(Route::Terminal);
            AppAction::OpenPlainTab { project: None }.dispatch(radio);
        };

        let rows = rows.read().clone();
        let length = rows.len();
        let device_name = client
            .read()
            .current()
            .map(|device| device.profile.name.clone());

        Page::new(
            VirtualScrollView::new_with_data(rows, |item, rows: &Vec<SessionRow>| {
                rows[item.index].clone()
            })
            .vertical()
            .expanded()
            .item_size(SessionRow::HEIGHT)
            .length(length),
        )
        .header(
            TopBar::new(NavDestination::Session.label())
                .map(device_name, TopBar::subtitle)
                .action(
                    rect()
                        .horizontal()
                        .cross_align(Alignment::Center)
                        .spacing(4.)
                        .child(
                            Button::new()
                                .flat()
                                .on_press(on_new_terminal)
                                .ripple()
                                .child(action_content(lucide::plus(), "New Terminal")),
                        )
                        .child(
                            Button::new()
                                .flat()
                                .rounded_full()
                                .width(Size::px(44.))
                                .height(Size::px(44.))
                                .padding(0.)
                                .on_press(on_session_menu)
                                .ripple()
                                .child(
                                    SvgViewer::new(lucide::ellipsis())
                                        .width(Size::px(20.))
                                        .height(Size::px(20.))
                                        .theme_stroke()
                                        .a11y_alt("Session actions"),
                                ),
                        ),
                ),
        )
    }
}

#[derive(Clone, PartialEq)]
enum SessionRow {
    Bots,
    BotGroup {
        id: TabId,
        name: String,
        icon: Option<BotIcon>,
    },
    BotPanel {
        id: TabId,
        title: String,
        icon: Option<BotIcon>,
    },
    Projects,
    Terminals,
    Message(&'static str),
    Project(ProjectId),
    Worktree(ProjectId, WorktreeEntry),
    Tab {
        id: TabId,
        indented: bool,
    },
}

impl SessionRow {
    const HEIGHT: f32 = 52.;

    fn list(state: &AppState, catalog: Option<&AgentCatalog>) -> Vec<Self> {
        let mut rows = Vec::new();
        Self::append_standalone_bots(&mut rows, state, catalog);
        rows.push(Self::Projects);
        if state.projects.is_empty() {
            rows.push(Self::Message("No projects in this session."));
        }

        for project in &state.projects {
            rows.push(Self::Project(project.id));
            if project.collapsed {
                continue;
            }

            let entries = state.worktree_entries(project);
            let worktree_tabs: HashSet<_> = entries.iter().filter_map(|entry| entry.tab).collect();
            for entry in entries {
                let tab = entry.tab.and_then(|id| state.tab(id));
                rows.push(Self::Worktree(project.id, entry));
                if let Some(tab) = tab {
                    tab.panels.visit_leaves(&mut |leaf, _, _| {
                        if let Some(agent) = leaf.agent() {
                            rows.push(Self::bot_panel(agent, catalog));
                        }
                    });
                }
            }
            for tab in state
                .tabs
                .iter()
                .filter(|tab| tab.project == Some(project.id) && !worktree_tabs.contains(&tab.id))
            {
                Self::append_terminal(&mut rows, tab, true, catalog);
            }
        }

        rows.push(Self::Terminals);
        let loose_start = rows.len();
        for tab in state.tabs.iter().filter(|tab| {
            tab.project.is_none_or(|id| state.project(id).is_none()) && !tab.is_standalone_bot()
        }) {
            Self::append_terminal(&mut rows, tab, false, catalog);
        }
        if rows.len() == loose_start {
            rows.push(Self::Message(if state.tabs.is_empty() {
                "No open terminals."
            } else {
                "No terminals outside projects."
            }));
        }
        rows
    }

    fn append_terminal(
        rows: &mut Vec<Self>,
        tab: &Tab,
        indented: bool,
        catalog: Option<&AgentCatalog>,
    ) {
        rows.push(Self::Tab {
            id: tab.id,
            indented,
        });
        if tab.panels.is_split() {
            tab.panels.visit_leaves(&mut |leaf, _, _| {
                if let Some(agent) = leaf.agent() {
                    rows.push(Self::bot_panel(agent, catalog));
                }
            });
        }
    }

    fn bot_panel(agent: &AgentPanel, catalog: Option<&AgentCatalog>) -> Self {
        Self::BotPanel {
            id: agent.panel_id,
            title: agent.display_title_with_catalog(catalog).to_owned(),
            icon: BotIcon::for_agent(agent, catalog),
        }
    }

    fn bot_row(title: &str, icon: Option<BotIcon>) -> WorkspaceRow {
        WorkspaceRow::new(title, rect().maybe_child(icon.map(|icon| icon.badge(18.))))
    }

    fn append_standalone_bots(
        rows: &mut Vec<Self>,
        state: &AppState,
        catalog: Option<&AgentCatalog>,
    ) {
        let mut indices = HashMap::new();
        let mut groups = Vec::<(_, Vec<Self>)>::new();
        for tab in state
            .tabs
            .iter()
            .filter(|tab| tab.project.is_none() && tab.is_standalone_bot())
        {
            let Some(agent) = tab.panels.agent() else {
                continue;
            };
            let Some(saved_profile) = &agent.profile else {
                continue;
            };
            let index = *indices.entry(saved_profile.id).or_insert_with(|| {
                let index = groups.len();
                let profile = catalog
                    .and_then(|catalog| catalog.profile(saved_profile.id))
                    .unwrap_or(saved_profile);
                groups.push((profile, Vec::new()));
                index
            });
            groups[index].1.push(Self::bot_panel(agent, catalog));
        }
        if groups.is_empty() {
            return;
        }

        rows.push(Self::Bots);
        for (profile, panels) in groups {
            rows.push(Self::BotGroup {
                id: profile.id,
                name: profile.name.clone(),
                icon: BotIcon::for_profile(profile),
            });
            rows.extend(panels);
        }
    }
}

impl Component for SessionRow {
    fn render_key(&self) -> DiffKey {
        match self {
            Self::Bots => DiffKey::from(&"bots"),
            Self::BotGroup { id, .. } => DiffKey::from(&("bot-group", id)),
            Self::BotPanel { id, .. } => DiffKey::from(&("bot-panel", id)),
            Self::Projects => DiffKey::from(&"projects"),
            Self::Terminals => DiffKey::from(&"terminals"),
            Self::Message(text) => DiffKey::from(&("message", text)),
            Self::Project(id) => DiffKey::from(&("project", id)),
            Self::Worktree(project, entry) => {
                DiffKey::from(&("worktree", project, &entry.worktree.path))
            }
            Self::Tab { id, .. } => DiffKey::from(&("tab", id)),
        }
    }

    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let bots = use_radio(AppChannel::Bots);
        let state = radio.read();
        let active = state.active_tab().map(|tab| tab.id);
        let theme = use_theme();
        let theme = theme.read();
        let secondary = theme.color(ColorRole::TextSecondary);
        let caption = |text| label().text(text).caption().color(secondary);
        let indented = matches!(self, Self::Worktree(..) | Self::Tab { indented: true, .. });
        let padding = if matches!(self, Self::BotPanel { .. }) {
            (0., 12., 2., 52.)
        } else if matches!(self, Self::BotGroup { .. }) {
            (4., 12., 4., 32.)
        } else if matches!(self, Self::Worktree(..) | Self::Tab { .. }) {
            (0., 12., 2., if indented { 32. } else { 12. })
        } else {
            (4., 12., 4., 12.)
        };

        let content = match self {
            Self::Bots => Some(caption("Bots").into_element()),
            Self::BotGroup { name, icon, .. } => Some(Self::bot_row(name, *icon).into_element()),
            Self::BotPanel { id, title, icon } => {
                let id = *id;
                let selected = state.agent_panel(id).is_some_and(|(tab, panel)| {
                    active == Some(tab.id) && tab.active_panel == panel
                });
                let on_press = move |_| {
                    let mut state = radio.write();
                    let Some((tab_id, panel)) =
                        state.agent_panel(id).map(|(tab, panel)| (tab.id, panel))
                    else {
                        return;
                    };
                    state.switch_to_tab(tab_id);
                    if let Some(tab) = state.tab_mut(tab_id) {
                        tab.activate_panel(panel);
                    }
                    drop(state);
                    RouterContext::get().push(Route::BotPanel { panel_id: id });
                };

                Some(
                    Button::new()
                        .flat()
                        .expanded()
                        .maybe(selected, |button| {
                            button.background(theme.color(ColorRole::Active))
                        })
                        .on_press(on_press)
                        .ripple()
                        .child(Self::bot_row(title, *icon))
                        .into_element(),
                )
            }
            Self::Projects => {
                let on_press = |_| RouterContext::get().push(Route::AddProject);

                Some(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::flex())
                        .cross_align(Alignment::Center)
                        .child(caption("Projects").width(Size::flex(1.)))
                        .child(
                            Button::new()
                                .flat()
                                .on_press(on_press)
                                .ripple()
                                .child(action_content(lucide::folder_plus(), "Add Project")),
                        )
                        .into_element(),
                )
            }
            Self::Terminals => Some(caption("Terminals").into_element()),
            Self::Message(text) => Some(caption(*text).into_element()),
            Self::Project(id) => state.project(*id).map(|project| {
                let id = project.id;
                let expanded = !project.collapsed;
                let only_active = project.only_active_worktrees;
                let menu = move || {
                    let (icon, text) = if only_active {
                        (lucide::list(), "Show all worktrees")
                    } else {
                        (lucide::activity(), "Show only active worktrees")
                    };
                    let on_press = move |_| radio.write().toggle_only_active_worktrees(id);

                    Menu::new().child(
                        MenuItem::new()
                            .on_press(on_press)
                            .child(action_content(icon, text)),
                    )
                };

                let on_press = move |_| radio.write().toggle_project_collapsed(id);

                let on_secondary_down = move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    ContextMenu::open_from_down(menu());
                };

                let on_long_press = move |_| ContextMenu::open(menu());

                LongPress::new(on_long_press)
                    .child(
                        Button::new()
                            .flat()
                            .expanded()
                            .background(theme.color(ColorRole::SurfaceTertiary))
                            .on_press(on_press)
                            .on_secondary_down(on_secondary_down)
                            .ripple()
                            .child(
                                WorkspaceRow::new(
                                    &project.name,
                                    SvgViewer::new(lucide::folder_git_2())
                                        .width(Size::px(18.))
                                        .height(Size::px(18.))
                                        .theme_stroke(),
                                )
                                .trailing(
                                    SvgViewer::new(if expanded {
                                        lucide::chevron_down()
                                    } else {
                                        lucide::chevron_right()
                                    })
                                    .width(Size::px(16.))
                                    .height(Size::px(16.))
                                    .theme_stroke()
                                    .a11y_builder(move |node| node.set_expanded(expanded)),
                                ),
                            ),
                    )
                    .into_element()
            }),
            Self::Worktree(project, entry) => {
                let tab = entry.tab.and_then(|id| state.tab(id));
                Some(
                    SessionEntry {
                        active: tab.is_some_and(|tab| active == Some(tab.id)),
                        row: WorkspaceRow::for_worktree(&entry.worktree, tab),
                        target: tab.map_or_else(
                            || EntryTarget::Worktree {
                                project: *project,
                                path: entry.worktree.path.clone(),
                            },
                            |tab| EntryTarget::Tab {
                                id: tab.id,
                                worktree: true,
                            },
                        ),
                    }
                    .into_element(),
                )
            }
            Self::Tab { id, .. } => state.tab(*id).map(|tab| {
                let bots = bots.read();
                let catalog = bots
                    .bots
                    .catalog
                    .as_ref()
                    .and_then(|result| result.as_ref().ok());
                SessionEntry::for_tab(tab, active, catalog).into_element()
            }),
        };

        rect()
            .width(Size::fill())
            .height(Size::px(Self::HEIGHT))
            .padding(padding)
            .main_align(Alignment::Center)
            .maybe_child(content)
    }
}

#[derive(Clone, PartialEq)]
enum EntryTarget {
    Tab { id: TabId, worktree: bool },
    Worktree { project: ProjectId, path: PathBuf },
}

#[derive(PartialEq)]
struct SessionEntry {
    active: bool,
    row: WorkspaceRow,
    target: EntryTarget,
}

impl SessionEntry {
    fn for_tab(tab: &Tab, active: Option<TabId>, catalog: Option<&AgentCatalog>) -> Self {
        Self {
            active: active == Some(tab.id),
            row: WorkspaceRow::for_tab(tab, catalog),
            target: EntryTarget::Tab {
                id: tab.id,
                worktree: tab.worktree.is_some(),
            },
        }
    }
}

impl Component for SessionEntry {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let theme = use_theme();

        let target = self.target.clone();
        let menu = if let EntryTarget::Tab { id, worktree } = target {
            Some(move || {
                let on_press = move |_| AppAction::CloseTab { tab_id: id }.dispatch(radio);

                Menu::new().child(MenuItem::new().on_press(on_press).child(if worktree {
                    action_content(lucide::moon(), "Sleep")
                } else {
                    action_content(lucide::x(), "Close")
                }))
            })
        } else {
            None
        };

        let on_secondary_down = move |event: Event<PressEventData>| {
            if let Some(menu) = menu {
                event.stop_propagation();
                ContextMenu::open_from_down(menu());
            }
        };

        let on_press = move |_| {
            match &target {
                EntryTarget::Tab { id, .. } => radio.write().switch_to_tab(*id),
                EntryTarget::Worktree { project, path } => AppAction::OpenWorktree {
                    project: *project,
                    path: path.clone(),
                }
                .dispatch(radio),
            }
            RouterContext::get().push(Route::Terminal);
        };

        let on_long_press = move |_| {
            if let Some(menu) = menu {
                ContextMenu::open(menu());
            }
        };

        let selected = theme.read().color(ColorRole::Active);

        LongPress::new(on_long_press)
            .enabled(menu.is_some())
            .height(Size::fill())
            .child(
                Button::new()
                    .flat()
                    .expanded()
                    .height(Size::fill())
                    .maybe(self.active, |el| el.background(selected))
                    .on_secondary_down(on_secondary_down)
                    .on_press(on_press)
                    .ripple()
                    .child(
                        rect()
                            .width(Size::fill())
                            .a11y_alt("Open terminal")
                            .child(self.row.clone()),
                    ),
            )
    }
}
