use std::collections::HashMap;

use marcterm_ui::state::{Project, WorktreeEntry};

use crate::shell::workspace::tab_bar::{GroupRow, GroupTarget, SidebarItem};

impl SidebarItem {
    pub(super) fn append_worktrees(
        items: &mut Vec<Self>,
        project: &Project,
        entries: Vec<WorktreeEntry>,
        compact: bool,
        row: impl Fn(WorktreeEntry, usize, bool) -> Self,
    ) {
        if project.only_active_worktrees && !project.filtering {
            items.extend(
                entries
                    .into_iter()
                    .enumerate()
                    .map(|(index, entry)| row(entry, index, false)),
            );
            return;
        }

        let mut membership = HashMap::new();
        let mut grouped = Vec::with_capacity(project.groups.len());
        for (index, group) in project.groups.iter().enumerate() {
            for name in &group.worktrees {
                membership.entry(name.as_str()).or_insert(index);
            }
            grouped.push(Vec::new());
        }

        let mut index = 0;
        let mut ungrouped = Vec::new();
        for entry in entries {
            if entry.worktree.is_main {
                items.push(row(entry, index, false));
                index += 1;
            } else if let Some(&group) = membership.get(entry.worktree.name.as_str()) {
                grouped[group].push(entry);
            } else {
                ungrouped.push(entry);
            }
        }

        for (group, members) in project.groups.iter().zip(grouped) {
            let count = members.len();
            if count == 0 {
                continue;
            }
            items.push(Self::Group(GroupRow {
                target: GroupTarget::Worktrees(project.id),
                name: group.name.clone(),
                index,
                collapsed: group.collapsed,
                count,
                compact,
            }));
            if !group.collapsed {
                items.extend(
                    members
                        .into_iter()
                        .enumerate()
                        .map(|(offset, entry)| row(entry, index + offset, true)),
                );
            }
            index += count;
        }

        items.extend(
            ungrouped
                .into_iter()
                .enumerate()
                .map(|(offset, entry)| row(entry, index + offset, false)),
        );
    }
}
