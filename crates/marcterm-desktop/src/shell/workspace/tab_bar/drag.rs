use std::time::Duration;

use freya::animation::*;
use freya::icons::lucide;
use freya::prelude::*;

use crate::shell::workspace::tab_bar::bots::BotRow;
use crate::shell::workspace::tab_bar::branches::BranchRow;
use crate::shell::workspace::tab_bar::groups::{GroupRow, GroupTarget};
use crate::shell::workspace::tab_bar::tabs::TabButton;
use crate::shell::workspace::tab_bar::worktrees::{ProjectHeader, WorktreeFilterRow, WorktreeRow};
use freya::radio::RadioAsyncReducer;
use marcterm_ui::state::{AppAction, AppRadio, ProjectId, TabId};

/// Payload for every sidebar drag.
#[derive(Clone, PartialEq)]
pub(crate) enum DragPayload {
    Tab(TabId),
    Worktree(ProjectId, String),
    WorktreeGroup(ProjectId, String),
    TabGroup(Option<ProjectId>, String),
    Project(ProjectId),
}

#[derive(PartialEq, Clone)]
pub(crate) enum SidebarItem {
    Bot(BotRow),
    Header(ProjectHeader),
    Group(GroupRow),
    Worktree(WorktreeRow),
    Branch(BranchRow),
    WorktreeFilter(WorktreeFilterRow),
    Tab(TabButton),
    Divider(&'static str),
    LooseDrop,
}

impl SidebarItem {
    pub(super) const GAP: f32 = 4.;

    pub(super) fn row_key(&self) -> DiffKey {
        match self {
            Self::Bot(row) => row.render_key(),
            Self::Header(row) => DiffKey::from(&("project", row.id)),
            Self::Group(row) => row.render_key(),
            Self::Worktree(row) => DiffKey::from(&("worktree", row.project_id, &row.worktree.path)),
            Self::Branch(row) => row.render_key(),
            Self::WorktreeFilter(row) => row.render_key(),
            Self::Tab(row) => DiffKey::from(&("tab", row.tab_id)),
            Self::Divider(section) => DiffKey::from(&("divider", section)),
            Self::LooseDrop => DiffKey::from(&"loose-drop"),
        }
    }

    /// Item height plus the 4px gap below it.
    pub(crate) fn size(&self, scale: f32) -> f32 {
        let height = match self {
            SidebarItem::Bot(row) => row.height(scale),
            SidebarItem::Header(_) => 28.,
            SidebarItem::Group(_) => 28.,
            SidebarItem::Worktree(row) => row.height,
            SidebarItem::Branch(_) => 28.,
            SidebarItem::WorktreeFilter(_) => 34.,
            SidebarItem::Tab(tab) => {
                if tab.collapsed {
                    28.
                } else {
                    31.
                }
            }
            SidebarItem::Divider(_) => 1.,
            SidebarItem::LooseDrop => 24.,
        };
        height + Self::GAP
    }

    pub(crate) fn element(&self, mut radio: AppRadio) -> Element {
        match self {
            SidebarItem::Bot(
                row @ BotRow::Panel {
                    panel_id,
                    tab,
                    parent_index,
                    panel_index,
                    title,
                    ..
                },
            ) => animated_portal(("bot-panel", *panel_id))
                .key(("bot-panel", panel_id))
                .expanded()
                .animation_dependency((tab, parent_index, panel_index))
                .child(
                    TooltipContainer::new(Tooltip::new_text(title.clone()))
                        .position(AttachedPosition::Right)
                        .child(row.clone()),
                )
                .into_element(),
            SidebarItem::Bot(row) => row.clone().into_element(),
            SidebarItem::Header(header) => {
                let group_id = header.id;
                let zone = DragZone::new(DragPayload::Project(group_id))
                    .child(header.clone())
                    .show_while_dragging(false)
                    .drag_element(drag_chip(
                        Some(SvgViewer::new(lucide::folder_git_2())),
                        header.name.clone(),
                    ));
                let on_drop = move |payload: DragPayload| match payload {
                    DragPayload::Tab(dragged_id) => {
                        radio.async_apply(AppAction::ReparentTab {
                            tab_id: dragged_id,
                            project: Some(group_id),
                        });
                    }
                    DragPayload::Project(dragged_id) => {
                        radio.async_apply(AppAction::MoveProject {
                            from: dragged_id,
                            to: group_id,
                        });
                    }
                    DragPayload::Worktree(..)
                    | DragPayload::WorktreeGroup(..)
                    | DragPayload::TabGroup(..) => {}
                };

                DropZone::new(on_drop).child(zone).into_element()
            }
            SidebarItem::Group(group) => {
                let target = group.target;
                let group_name = group.name.clone();
                let payload = match target {
                    GroupTarget::Worktrees(project_id) => {
                        DragPayload::WorktreeGroup(project_id, group.name.clone())
                    }
                    GroupTarget::Tabs(container) => {
                        DragPayload::TabGroup(container, group.name.clone())
                    }
                };
                let inner = DragZone::new(payload)
                    .child(group.clone())
                    .show_while_dragging(false)
                    .drag_element(drag_chip(
                        Some(SvgViewer::new(lucide::folder())),
                        group.name.clone(),
                    ));
                let on_drop = move |payload: DragPayload| {
                    let action = match (target, payload) {
                        (
                            GroupTarget::Worktrees(project),
                            DragPayload::Worktree(dragged_project, name),
                        ) if dragged_project == project => Some(AppAction::AddWorktreeToGroup {
                            project,
                            group: group_name.clone(),
                            name,
                        }),
                        (
                            GroupTarget::Worktrees(project),
                            DragPayload::WorktreeGroup(dragged_project, name),
                        ) if dragged_project == project && name != group_name => {
                            Some(AppAction::MoveWorktreeGroupBefore {
                                project,
                                name,
                                target: group_name.clone(),
                            })
                        }
                        (GroupTarget::Tabs(project), DragPayload::Tab(tab_id)) => {
                            Some(AppAction::AppendTabToGroup {
                                tab_id,
                                project,
                                name: group_name.clone(),
                            })
                        }
                        (GroupTarget::Tabs(container), DragPayload::TabGroup(project, name))
                            if !(project == container && name == group_name) =>
                        {
                            radio
                                .read()
                                .tabs
                                .iter()
                                .find(|tab| {
                                    tab.project == container
                                        && tab.group.as_deref() == Some(group_name.as_str())
                                })
                                .map(|tab| AppAction::MoveTabGroup {
                                    project,
                                    name,
                                    target: tab.id,
                                })
                        }
                        _ => None,
                    };
                    if let Some(action) = action {
                        radio.async_apply(action);
                    }
                };

                let zone = DropZone::new(on_drop).child(inner);
                animated_portal(group.identity())
                    .key(group.identity())
                    .width(Size::fill())
                    .animation_dependency(group.index)
                    .child(zone)
                    .into_element()
            }
            SidebarItem::Worktree(row) => draggable_worktree_row(radio, row.clone()),
            SidebarItem::Branch(row) => row.clone().into_element(),
            SidebarItem::WorktreeFilter(row) => row.clone().into_element(),
            SidebarItem::Tab(tab) => draggable_tab(radio, tab.clone()),
            SidebarItem::Divider(_) => Self::divider().into_element(),
            SidebarItem::LooseDrop => {
                let on_drop = move |payload: DragPayload| {
                    if let DragPayload::Tab(dragged_id) = payload {
                        radio.async_apply(AppAction::ReparentTab {
                            tab_id: dragged_id,
                            project: None,
                        });
                    }
                };

                DropZone::new(on_drop)
                    .child(rect().expanded())
                    .into_element()
            }
        }
    }

    fn divider() -> Rect {
        rect()
            .width(Size::fill())
            .height(Size::px(1.))
            .background((70, 70, 70))
    }
}

pub(crate) fn drag_preview(content: impl IntoElement) -> Rect {
    let theme = consume_context::<State<Theme>>();
    let background = theme.read().color(ColorRole::Active);

    rect()
        .width(Size::px(260.))
        .background(background)
        .corner_radius(CornerRadius::new_all(999.))
        .padding(8.)
        .layer(Layer::Overlay)
        .shadow(
            Shadow::new()
                .x(0.)
                .y(2.)
                .blur(6.)
                .color(Color::from_argb(60, 0, 0, 0)),
        )
        .child(content)
}

fn drag_chip(icon: Option<SvgViewer>, text: String) -> Rect {
    drag_preview(
        rect()
            .horizontal()
            .spacing(6.)
            .cross_align(Alignment::Center)
            .map(icon, |el, icon| {
                el.child(
                    icon.width(Size::px(14.))
                        .height(Size::px(14.))
                        .stroke((230, 230, 230)),
                )
            })
            .child(
                label()
                    .text(text)
                    .theme_font_size(TextRole::Control)
                    .color((230, 230, 230))
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            ),
    )
}

fn animated_portal<T>(id: T) -> Portal<T> {
    Portal::new(id)
        .function(Function::Expo)
        .ease(Ease::Out)
        .duration(Duration::from_millis(200))
}

fn draggable_tab(mut radio: AppRadio, tab: TabButton) -> Element {
    let drop_tab_id = tab.tab_id;
    let index = tab.index;
    let drag_title = tab.title.clone();
    let tooltip = tab.title.clone();
    let on_drop = move |payload: DragPayload| match payload {
        DragPayload::Tab(dragged_id) => {
            radio.async_apply(AppAction::MoveTab {
                from: dragged_id,
                to: drop_tab_id,
            });
        }
        DragPayload::TabGroup(dragged_container, dragged_name) => {
            radio.async_apply(AppAction::MoveTabGroup {
                project: dragged_container,
                name: dragged_name,
                target: drop_tab_id,
            });
        }
        _ => {}
    };

    let zone = DropZone::new(on_drop).child(
        DragZone::new(DragPayload::Tab(tab.tab_id))
            .child(tab)
            .show_while_dragging(false)
            .drag_element(
                animated_portal(drop_tab_id)
                    .animation_dependency(index)
                    .child(drag_chip(None, drag_title)),
            ),
    );
    animated_portal(drop_tab_id)
        .key(("tab", drop_tab_id))
        .width(Size::fill())
        .animation_dependency(index)
        .child(
            TooltipContainer::new(Tooltip::new_text(tooltip))
                .position(AttachedPosition::Right)
                .child(zone),
        )
        .into_element()
}

/// Worktree drops change group membership without changing server order.
fn draggable_worktree_row(radio: AppRadio, row: WorktreeRow) -> Element {
    let project_id = row.project_id;
    let index = row.index;
    let name = row.worktree.name.clone();
    let target_name = name.clone();
    let row_key = name.clone();
    let tooltip = name.clone();

    let inner: Element = if row.is_main {
        row.into_element()
    } else {
        let drag_title = name.clone();
        DragZone::new(DragPayload::Worktree(project_id, name))
            .child(row)
            .show_while_dragging(false)
            .drag_element(
                animated_portal((project_id, drag_title.clone()))
                    .animation_dependency(index)
                    .child(drag_chip(
                        Some(SvgViewer::new(lucide::git_branch())),
                        drag_title,
                    )),
            )
            .into_element()
    };

    let on_drop = move |payload: DragPayload| {
        let DragPayload::Worktree(dragged_project, name) = payload else {
            return;
        };
        if dragged_project != project_id || name == target_name {
            return;
        }

        let action = {
            let state = radio.read();
            let Some(project) = state.project(project_id) else {
                return;
            };
            let target_group = project.group_of(&target_name);
            if project.group_of(&name) == target_group {
                return;
            }

            match target_group {
                Some(index) => AppAction::AddWorktreeToGroup {
                    project: project_id,
                    group: project.groups[index].name.clone(),
                    name,
                },
                None => AppAction::RemoveWorktreeFromGroup {
                    project: project_id,
                    name,
                },
            }
        };
        action.dispatch(radio);
    };

    let zone = DropZone::new(on_drop).child(inner);

    animated_portal((project_id, row_key.clone()))
        .key(&("worktree", project_id.0, row_key))
        .width(Size::fill())
        .animation_dependency(index)
        .child(
            TooltipContainer::new(Tooltip::new_text(tooltip))
                .position(AttachedPosition::Right)
                .child(zone),
        )
        .into_element()
}
