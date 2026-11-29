use std::collections::HashSet;
use std::path::PathBuf;

use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;
use freya::router::RouterContext;
use freya_gestures::LongPress;
use freya_page::Page;
use marcterm_ui::remote::ClientContext;
use marcterm_ui::state::{AppAction, AppChannel, AppState, ProjectId, Tab, TabId, WorktreeEntry};
use marcterm_ui::{RoundedRippleExt, WorkspaceRow};

use crate::shell::{
    action_content, navigation_bar::NavDestination, routes::Route, top_bar::TopBar,
};

#[derive(PartialEq)]
pub(super) struct SessionTree;

impl Component for SessionTree {
    fn render(&self) -> impl IntoElement {
        let client = use_hook(ClientContext::get);
        let radio = use_radio(AppChannel::Tabs);
        let rows = use_memo(move || SessionRow::list(&radio.read()));

        let on_session_menu = move |_| {
            let on_press = move |_| {
                let router = RouterContext::get();
                client.leave_session();
                while router.current::<Route>().workspace() && router.can_go_back() {
                    router.go_back();
                }
                if router.current::<Route>() != Route::Sessions {
                    router.replace(Route::Sessions);
                }
            };

            ContextMenu::open(
                Menu::new().child(
                    MenuItem::new()
                        .on_press(on_press)
                        .child(action_content(lucide::log_out(), "Leave session")),
                ),
            );
        };

        let on_new_terminal = move |_| {
            RouterContext::get().push(Route::Terminal);
            AppAction::OpenPlainTab { project: None }.dispatch(radio);
        };

        let rows = rows.read().clone();
        let length = rows.len();

        Page::new(
            VirtualScrollView::new_with_data(rows, |item, rows: &Vec<SessionRow>| {
                rows[item.index].clone().into_element()
            })
            .vertical()
            .expanded()
            .item_size(SessionRow::HEIGHT)
            .length(length),
        )
        .header(
            TopBar::new(NavDestination::Session.label()).action(
                rect()
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .spacing(4.)
                    .child(
                        Button::new()
                            .flat()
                            .on_press(on_new_terminal)
                            .rounded_ripple()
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
                            .rounded_ripple()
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
    Projects,
    Terminals,
    Message(&'static str),
    Project(ProjectId),
    Worktree(ProjectId, WorktreeEntry),
    Tab { id: TabId, indented: bool },
}

impl SessionRow {
    const HEIGHT: f32 = 52.;

    fn list(state: &AppState) -> Vec<Self> {
        let mut rows = vec![Self::Projects];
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
            rows.extend(
                entries
                    .into_iter()
                    .map(|entry| Self::Worktree(project.id, entry)),
            );
            rows.extend(state.tabs.iter().filter_map(|tab| {
                (tab.project == Some(project.id) && !worktree_tabs.contains(&tab.id)).then_some(
                    Self::Tab {
                        id: tab.id,
                        indented: true,
                    },
                )
            }));
        }

        rows.push(Self::Terminals);
        let loose_start = rows.len();
        rows.extend(state.tabs.iter().filter_map(|tab| {
            tab.project
                .is_none_or(|id| state.project(id).is_none())
                .then_some(Self::Tab {
                    id: tab.id,
                    indented: false,
                })
        }));
        if rows.len() == loose_start {
            rows.push(Self::Message(if state.tabs.is_empty() {
                "No open terminals."
            } else {
                "No terminals outside projects."
            }));
        }
        rows
    }
}

impl Component for SessionRow {
    fn render_key(&self) -> DiffKey {
        match self {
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
        let state = radio.read();
        let active = state.active_tab().map(|tab| tab.id);
        let theme = use_theme();
        let theme = theme.read();
        let secondary = *theme.get_var::<Color>(ColorRole::TextSecondary.key());
        let caption = |text| label().text(text).caption().color(secondary);
        let indented = matches!(self, Self::Worktree(..) | Self::Tab { indented: true, .. });
        let padding = if matches!(self, Self::Worktree(..) | Self::Tab { .. }) {
            (0., 12., 2., if indented { 32. } else { 12. })
        } else {
            (4., 12., 4., 12.)
        };

        let content = match self {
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
                                .rounded_ripple()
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
                            .background(*theme.get_var::<Color>(ColorRole::SurfaceTertiary.key()))
                            .on_press(on_press)
                            .on_secondary_down(on_secondary_down)
                            .rounded_ripple()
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
            Self::Tab { id, .. } => state
                .tab(*id)
                .map(|tab| SessionEntry::for_tab(tab, active).into_element()),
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
    fn for_tab(tab: &Tab, active: Option<TabId>) -> Self {
        Self {
            active: active == Some(tab.id),
            row: WorkspaceRow::for_tab(tab),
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
        let selected = *use_theme().read().get_var::<Color>(ColorRole::Active.key());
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

        LongPress::new(on_long_press)
            .enabled(menu.is_some())
            .height(Size::fill())
            .child(
                Button::new()
                    .flat()
                    .expanded()
                    .maybe(self.active, |el| el.background(selected))
                    .on_secondary_down(on_secondary_down)
                    .on_press(on_press)
                    .rounded_ripple()
                    .child(
                        rect()
                            .width(Size::fill())
                            .a11y_alt("Open terminal")
                            .child(self.row.clone()),
                    ),
            )
    }
}
