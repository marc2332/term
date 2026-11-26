mod actions;
mod branches;
mod drag;
mod groups;
mod menus;
mod rename;
mod tabs;
mod worktrees;

use std::collections::HashMap;
use std::time::Duration;

use async_io::Timer;
use freya::prelude::*;
use freya::radio::*;

use crate::components::app::WorkspaceViewport;
use crate::components::tab_bar::actions::bottom_actions;
use crate::components::tab_bar::branches::BranchRow;
use crate::components::tab_bar::drag::SidebarItem;
use crate::components::tab_bar::groups::{GroupRow, GroupTarget};
use crate::components::tab_bar::tabs::TabButton;
use crate::components::tab_bar::worktrees::{
    OpenTab, ProjectHeader, WorktreeFilterRow, WorktreeRow, format_age,
};
use crate::components::titlebar::Titlebar;
use crate::remote::DevicePicker;
use crate::state::{AppChannel, ProjectId, Tab, TabId, WorktreeEntry};
use crate::workspace::current_backend;

pub(crate) use crate::components::tab_bar::drag::drag_preview;
pub(crate) use crate::components::tab_bar::menus::{menu_item, menu_separator};
pub(crate) use crate::components::tab_bar::rename::use_rename;

#[derive(PartialEq, Clone, Copy)]
pub struct TabBar;

impl Component for TabBar {
    fn render(&self) -> impl IntoElement {
        let viewport = use_hook(WorkspaceViewport::get);
        let compact_layout = viewport.compact;
        let radio = use_radio(AppChannel::Tabs);
        let mut tick = use_state(|| 0u32);

        // Update age labels every minute.
        use_hook(move || {
            spawn(async move {
                loop {
                    Timer::after(Duration::from_secs(60)).await;
                    *tick.write() += 1;
                }
            });
        });

        let (items, sidebar_collapsed) = {
            let _ = *tick.read();
            let state = radio.read();
            let sidebar_collapsed = state.sidebar_collapsed && !compact_layout;
            let index_of: HashMap<TabId, usize> = state
                .display_order()
                .into_iter()
                .enumerate()
                .map(|(i, id)| (id, i))
                .collect();
            let active_id = state.active_tab().map(|t| t.id);
            let tab_button = |tab: &Tab, in_group: bool| TabButton {
                tab_id: tab.id,
                index: index_of.get(&tab.id).copied().unwrap_or(0),
                title: tab.display_title().to_string(),
                program_icon: tab.program_icon(),
                progress: tab.progress(),
                custom_title: tab.custom_title.clone().unwrap_or_default(),
                is_active: active_id == Some(tab.id),
                collapsed: sidebar_collapsed,
                in_group,
            };

            // Tab rows for one container, group headers at their first member.
            let tab_section =
                |items: &mut Vec<SidebarItem>, tabs: Vec<&Tab>, container: Option<ProjectId>| {
                    let mut emitted: Vec<&str> = vec![];
                    for (position, tab) in tabs.iter().enumerate() {
                        let Some(group) = &tab.group else {
                            items.push(SidebarItem::Tab(tab_button(tab, false)));
                            continue;
                        };
                        if emitted.iter().any(|name| name == group) {
                            continue;
                        }
                        emitted.push(group);
                        let members: Vec<&&Tab> = tabs[position..]
                            .iter()
                            .filter(|member| member.group.as_deref() == Some(group.as_str()))
                            .collect();
                        let collapsed = state
                            .collapsed_tab_groups
                            .contains(&(container, group.clone()));
                        items.push(SidebarItem::Group(GroupRow {
                            target: GroupTarget::Tabs(container),
                            name: group.clone(),
                            index: index_of.get(&tab.id).copied().unwrap_or(0),
                            collapsed,
                            count: members.len(),
                            compact: sidebar_collapsed,
                        }));
                        if !collapsed {
                            items.extend(
                                members
                                    .into_iter()
                                    .map(|member| SidebarItem::Tab(tab_button(member, true))),
                            );
                        }
                    }
                };

            let mut items: Vec<SidebarItem> = vec![];
            for project in &state.projects {
                items.push(SidebarItem::Header(ProjectHeader {
                    id: project.id,
                    name: project.name.clone(),
                    collapsed: project.collapsed,
                    filtering: project.filtering,
                    only_active: project.only_active_worktrees,
                    compact: sidebar_collapsed,
                }));
                if project.collapsed {
                    continue;
                }
                let worktree_row = |entry: WorktreeEntry, index: usize, in_group: bool| {
                    let open_tab = entry.tab.and_then(|id| state.tab(id));
                    let age = match open_tab {
                        Some(tab) => Some(format_age(tab.last_output.elapsed())),
                        None => entry
                            .worktree
                            .last_commit
                            .and_then(|time| time.elapsed().ok())
                            .map(format_age),
                    };
                    SidebarItem::Worktree(WorktreeRow {
                        project_id: project.id,
                        index,
                        is_main: entry.worktree.is_main,
                        in_group,
                        worktree: entry.worktree,
                        tab: open_tab.map(|t| OpenTab {
                            id: t.id,
                            index: index_of.get(&t.id).copied().unwrap_or(0),
                            active: active_id == Some(t.id),
                            program_icon: t.program_icon(),
                            progress: t.progress(),
                        }),
                        age,
                        compact: sidebar_collapsed,
                    })
                };

                if project.filtering && !sidebar_collapsed {
                    items.push(SidebarItem::WorktreeFilter(WorktreeFilterRow {
                        project_id: project.id,
                    }));
                }
                let rows = state.worktree_entries(project);

                let group_of = |entry: &WorktreeEntry| {
                    (!entry.worktree.is_main)
                        .then(|| project.group_of(&entry.worktree.name))
                        .flatten()
                };
                let mut row_index = 0;
                if project.only_active_worktrees && !project.filtering {
                    for entry in rows {
                        items.push(worktree_row(entry, row_index, false));
                        row_index += 1;
                    }
                } else {
                    for entry in rows.iter().filter(|entry| entry.worktree.is_main) {
                        items.push(worktree_row(entry.clone(), row_index, false));
                        row_index += 1;
                    }
                    for (group_index, group) in project.groups.iter().enumerate() {
                        let members: Vec<_> = rows
                            .iter()
                            .filter(|entry| group_of(entry) == Some(group_index))
                            .collect();
                        if members.is_empty() {
                            continue;
                        }
                        items.push(SidebarItem::Group(GroupRow {
                            target: GroupTarget::Worktrees(project.id),
                            name: group.name.clone(),
                            index: row_index,
                            collapsed: group.collapsed,
                            count: members.len(),
                            compact: sidebar_collapsed,
                        }));
                        for member in members {
                            if !group.collapsed {
                                items.push(worktree_row(member.clone(), row_index, true));
                            }
                            row_index += 1;
                        }
                    }
                    for entry in rows
                        .into_iter()
                        .filter(|entry| !entry.worktree.is_main && group_of(entry).is_none())
                    {
                        items.push(worktree_row(entry, row_index, false));
                        row_index += 1;
                    }
                }
                for branch in state.branch_entries(project) {
                    items.push(SidebarItem::Branch(BranchRow {
                        project_id: project.id,
                        name: branch.name.clone(),
                        pending: project.pending_branches.contains(&branch.name),
                        compact: sidebar_collapsed,
                        age: branch
                            .last_commit
                            .and_then(|time| time.elapsed().ok())
                            .map(format_age),
                    }));
                }
                tab_section(
                    &mut items,
                    state
                        .tabs
                        .iter()
                        .filter(|t| t.project == Some(project.id) && t.worktree.is_none())
                        .collect(),
                    Some(project.id),
                );
            }
            let mut loose: Vec<SidebarItem> = vec![];
            tab_section(
                &mut loose,
                state.tabs.iter().filter(|t| t.project.is_none()).collect(),
                None,
            );
            if !state.projects.is_empty() && !loose.is_empty() {
                items.push(SidebarItem::Divider);
            }
            items.extend(loose);
            items.push(SidebarItem::LooseDrop);
            (items, sidebar_collapsed)
        };

        let has_device_picker = current_backend().is_some();
        let mobile_padding = *use_theme().read().get_var::<Gaps>(PaddingRole::TIGHT.key());
        let list = if compact_layout {
            ScrollView::new()
                .width(Size::fill())
                .height(Size::flex(1.))
                .show_scrollbar(false)
                .child(
                    rect()
                        .width(Size::fill())
                        .spacing(4.)
                        .children(items.iter().map(|item| item.element(radio, true))),
                )
                .into_element()
        } else {
            let sizes: Vec<_> = items.iter().map(SidebarItem::size).collect();
            let length = items.len();
            VirtualScrollView::new_with_data(items, move |item, items| {
                rect()
                    .key(item.index)
                    .width(Size::fill())
                    .height(Size::px(item.size))
                    .padding((0., 0., 4., 0.))
                    .child(items[item.index].element(radio, false))
                    .into()
            })
            .length(length)
            .item_size(move |index: usize| sizes[index])
            .show_scrollbar(false)
            .width(Size::fill())
            .height(Size::flex(1.))
            .into_element()
        };

        rect()
            .expanded()
            .overflow(Overflow::Clip)
            .padding(if compact_layout {
                mobile_padding
            } else if sidebar_collapsed {
                Gaps::new(0., 8., 6., 0.)
            } else {
                Gaps::new_all(0.)
            })
            .spacing(4.)
            .vertical()
            .content(Content::flex())
            .maybe(!compact_layout, |el| {
                el.child(if sidebar_collapsed {
                    Titlebar::Compact
                } else if has_device_picker {
                    Titlebar::WithDevicePicker
                } else {
                    Titlebar::Standard
                })
            })
            .maybe(compact_layout && has_device_picker, |el| {
                el.child(DevicePicker::Sidebar).child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(1.))
                        .background((61, 61, 68)),
                )
            })
            .child(list)
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(1.))
                    .background((70, 70, 70)),
            )
            .child(bottom_actions(radio, sidebar_collapsed))
    }
}
