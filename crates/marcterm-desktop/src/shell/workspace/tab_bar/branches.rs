use std::time::SystemTime;

use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::use_radio;

use marcterm_ui::WorkspaceRow;
use marcterm_ui::state::{AppAction, AppChannel, ProjectId};

use crate::shell::workspace::tab_bar::worktree_item::WorktreeItem;

#[derive(PartialEq, Clone)]
pub(crate) struct BranchRow {
    pub project_id: ProjectId,
    pub name: String,
    pub pending: bool,
    pub compact: bool,
    pub last_commit: Option<SystemTime>,
}

impl Component for BranchRow {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&("branch", self.project_id.0, self.name.as_str()))
    }

    fn render(&self) -> impl IntoElement {
        let radio = use_radio(AppChannel::Tabs);
        let theme = use_theme();
        let project = self.project_id;
        let branch = self.name.clone();
        let action = format!("Create worktree for branch {}", branch);

        let on_press = move |_| {
            AppAction::CreateWorktree {
                project,
                branch: branch.clone(),
            }
            .dispatch(radio);
        };

        let icon = SvgViewer::new(lucide::git_branch_plus())
            .width(Size::px(14.))
            .height(Size::px(14.))
            .stroke((120, 120, 130));
        let content = if self.compact {
            rect().expanded().center().child(icon)
        } else {
            let badge = label()
                .text(if self.pending {
                    "creating..."
                } else {
                    "branch"
                })
                .overline()
                .color((110, 110, 120));
            WorktreeItem::content(
                WorkspaceRow::for_branch(&self.name, icon)
                    .age(self.last_commit.and_then(|time| time.elapsed().ok()))
                    .trailing(badge),
            )
        };

        TooltipContainer::new(Tooltip::new_text(action.clone()))
            .position(AttachedPosition::Right)
            .child(
                Button::new()
                    .width(Size::fill())
                    .flat()
                    .height(Size::px(28.))
                    .compact()
                    .enabled(!self.pending)
                    .color((120, 120, 130))
                    .hover_background(theme.read().color(ColorRole::Active))
                    .on_press(on_press)
                    .child(content.a11y_alt(action)),
            )
    }
}
