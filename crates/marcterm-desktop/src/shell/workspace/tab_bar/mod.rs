use marcterm_ui::BotIcon;
mod actions;
mod bots;
mod branches;
mod drag;
mod groups;
mod heading;
mod menus;
mod sections;
mod tabs;
mod worktree_item;
mod worktrees;

use std::collections::HashMap;
use std::time::Duration;

use async_io::Timer;
use freya::prelude::*;
use freya::radio::*;

use crate::shell::chrome::Titlebar;
use crate::shell::workspace::WorkspaceViewport;
use crate::shell::workspace::tab_bar::actions::bottom_actions;
use crate::shell::workspace::tab_bar::bots::BotRow;
use crate::shell::workspace::tab_bar::branches::BranchRow;
use crate::shell::workspace::tab_bar::drag::SidebarItem;
use crate::shell::workspace::tab_bar::groups::{GroupRow, GroupTarget};
use crate::shell::workspace::tab_bar::tabs::TabButton;
use crate::shell::workspace::tab_bar::worktrees::{
    OpenTab, ProjectHeader, WorktreeFilterRow, WorktreeRow,
};
use marcterm_ui::WorkspaceRow;
use marcterm_ui::state::{AppChannel, ProjectId, Tab, TabId, WorktreeEntry};
use marcterm_ui::workspace::current_backend;

pub(crate) use crate::shell::workspace::tab_bar::drag::drag_preview;

const LEADING_INSET: f32 = 3.;
const TRAILING_INSET: f32 = 6.;

#[derive(PartialEq, Clone, Copy)]
pub struct TabBar;

impl Component for TabBar {
    fn render(&self) -> impl IntoElement {
        let viewport = use_hook(WorkspaceViewport::get);
        let radio = use_radio(AppChannel::Tabs);
        let mut tick = use_state(|| 0u32);
        let bots = use_radio(AppChannel::Bots);
        let theme = use_theme();

        // Update age labels every minute.
        use_future(move || async move {
            loop {
                Timer::after(Duration::from_secs(60)).await;
                *tick.write() += 1;
            }
        });
        let items = use_memo(move || {
            let _ = *tick.read();
            let state = radio.read();
            let sidebar_collapsed = *viewport.sidebar_collapsed.read();
            let scale = *theme.read().get_var::<f32>(TextRole::Control.key()) / 14.;
            let index_of: HashMap<TabId, usize> = state
                .display_order()
                .into_iter()
                .enumerate()
                .map(|(i, id)| (id, i))
                .collect();
            let active_id = state.active_tab().map(|t| t.id);
            let bot_state = bots.read();
            let catalog = bot_state
                .bots
                .catalog
                .as_ref()
                .and_then(|result| result.as_ref().ok());
            let tab_button = |tab: &Tab, in_group: bool| TabButton {
                tab_id: tab.id,
                index: index_of.get(&tab.id).copied().unwrap_or(0),
                title: tab.display_title_with_catalog(catalog).to_owned(),
                program_icon: tab.program_icon(),
                agent_icon: tab
                    .panels
                    .agent()
                    .filter(|agent| !agent.is_profile_bot())
                    .and_then(|agent| BotIcon::for_agent(agent, catalog)),
                progress: tab.progress(),
                custom_title: tab.custom_title.clone().unwrap_or_default(),
                is_active: active_id == Some(tab.id),
                collapsed: sidebar_collapsed,
                height: WorktreeRow::desktop_height(scale, false),
                in_group,
            };

            // Tab rows for one container, group headers at their first member.
            let tab_section =
                |items: &mut Vec<SidebarItem>, tabs: Vec<&Tab>, container: Option<ProjectId>| {
                    let mut groups: HashMap<&str, Vec<&Tab>> = HashMap::new();
                    for &tab in &tabs {
                        if let Some(group) = tab.group.as_deref() {
                            groups.entry(group).or_default().push(tab);
                        }
                    }
                    for tab in tabs {
                        let Some(group) = &tab.group else {
                            items.push(SidebarItem::Tab(tab_button(tab, false)));
                            continue;
                        };
                        let Some(members) = groups.remove(group.as_str()) else {
                            continue;
                        };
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
                    let content = WorkspaceRow::for_desktop_worktree(&entry.worktree, open_tab);
                    let show_diff = !sidebar_collapsed
                        && entry.worktree.diff.is_some_and(|diff| !diff.is_clean());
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
                        }),
                        content,
                        height: WorktreeRow::desktop_height(scale, show_diff),
                        compact: sidebar_collapsed,
                    })
                };

                if project.filtering && !sidebar_collapsed {
                    items.push(SidebarItem::WorktreeFilter(WorktreeFilterRow {
                        project_id: project.id,
                    }));
                }
                SidebarItem::append_worktrees(
                    &mut items,
                    project,
                    state.worktree_entries(project),
                    sidebar_collapsed,
                    worktree_row,
                );
                for branch in state.branch_entries(project) {
                    items.push(SidebarItem::Branch(BranchRow {
                        project_id: project.id,
                        name: branch.name.clone(),
                        pending: project.pending_branches.contains(&branch.name),
                        compact: sidebar_collapsed,
                        last_commit: branch.last_commit,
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
                state
                    .tabs
                    .iter()
                    .filter(|tab| tab.project.is_none() && !tab.is_standalone_bot())
                    .collect(),
                None,
            );
            if !state.projects.is_empty() && !loose.is_empty() {
                items.push(SidebarItem::Divider("loose"));
            }
            items.extend(loose);
            let mut rows = Vec::new();
            if !sidebar_collapsed {
                BotRow::append_catalog(&mut rows, &bot_state);
            }
            for item in items {
                let tab = match &item {
                    SidebarItem::Worktree(row) => row
                        .tab
                        .and_then(|tab| state.tab(tab.id))
                        .map(|tab| (tab, row.index, row.in_group)),
                    SidebarItem::Tab(row) => state
                        .tab(row.tab_id)
                        .filter(|tab| tab.panels.is_split())
                        .map(|tab| (tab, row.index, row.in_group)),
                    _ => None,
                };
                rows.push(item);
                if !sidebar_collapsed && let Some((tab, index, grouped)) = tab {
                    BotRow::append_panels(
                        &mut rows,
                        tab,
                        index,
                        active_id == Some(tab.id),
                        grouped,
                        catalog,
                    );
                }
            }
            rows.push(SidebarItem::LooseDrop);
            (rows, sidebar_collapsed, scale)
        });
        let backend = use_hook(current_backend);

        let has_device_picker = backend.is_some();
        let (items, sidebar_collapsed, scale) = items.read().clone();
        let sizes: Vec<_> = items.iter().map(|item| item.size(scale)).collect();
        let length = items.len();
        let list = VirtualScrollView::new_with_data(items, move |item, items| {
            rect()
                .key(items[item.index].row_key())
                .width(Size::fill())
                .height(Size::px(item.size))
                .padding((0., 0., SidebarItem::GAP, 0.))
                .child(items[item.index].element(radio))
        })
        .length(length)
        .item_size(move |index: usize| sizes[index])
        .show_scrollbar(false)
        .width(Size::fill())
        .height(Size::flex(1.));

        rect()
            .expanded()
            .overflow(Overflow::Clip)
            .maybe(sidebar_collapsed, |el| el.padding((0., 8., 6., 0.)))
            .spacing(4.)
            .vertical()
            .content(Content::flex())
            .child(if sidebar_collapsed {
                Titlebar::Compact
            } else if has_device_picker {
                Titlebar::WithDevicePicker
            } else {
                Titlebar::Standard
            })
            .child(list)
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(1.))
                    .background((70, 70, 70)),
            )
            .child(bottom_actions(radio, sidebar_collapsed, viewport))
    }
}
