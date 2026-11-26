use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::use_radio;

use crate::components::app::WorkspaceViewport;
use crate::state::{AppAction, AppChannel, ProjectId};

#[derive(PartialEq, Clone)]
pub(crate) struct BranchRow {
    pub project_id: ProjectId,
    pub name: String,
    pub pending: bool,
    pub compact: bool,
    pub age: Option<String>,
}

impl Component for BranchRow {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&("branch", self.project_id.0, self.name.as_str()))
    }

    fn render(&self) -> impl IntoElement {
        let radio = use_radio(AppChannel::Tabs);
        let mobile = use_hook(WorkspaceViewport::get).compact;
        let theme = use_theme();
        let project = self.project_id;
        let branch = self.name.clone();
        let action = format!("Create worktree for branch {}", branch);

        TooltipContainer::new(Tooltip::new_text(action.clone()))
            .position(AttachedPosition::Right)
            .child(
                Button::new()
                    .width(Size::fill())
                    .flat()
                    .maybe(!mobile, |el| el.height(Size::px(28.)).compact())
                    .enabled(!self.pending)
                    .color((120, 120, 130))
                    .hover_background(*theme.read().get_var::<Color>(ColorRole::Active.key()))
                    .on_press(move |_| {
                        AppAction::CreateWorktree {
                            project,
                            branch: branch.clone(),
                        }
                        .dispatch(radio);
                    })
                    .child(
                        rect()
                            .width(Size::fill())
                            .horizontal()
                            .cross_align(Alignment::Center)
                            .spacing(6.)
                            .maybe(self.compact, |element| element.center())
                            .child(
                                rect().width(Size::px(28.)).center().child(
                                    SvgViewer::new(lucide::git_branch_plus())
                                        .width(Size::px(14.))
                                        .height(Size::px(14.))
                                        .stroke((120, 120, 130))
                                        .a11y_alt(action),
                                ),
                            )
                            .maybe(!self.compact, |element| {
                                element
                                    .child(
                                        paragraph()
                                            .width(Size::flex(1.))
                                            .max_lines(1)
                                            .text_overflow(TextOverflow::Ellipsis)
                                            .theme_font_size(TextRole::Control)
                                            .span(self.name.clone()),
                                    )
                                    .child(
                                        label()
                                            .text(if self.pending {
                                                "creating..."
                                            } else {
                                                "branch"
                                            })
                                            .overline()
                                            .color((110, 110, 120)),
                                    )
                                    .map(self.age.clone(), |element, age| {
                                        element.child(
                                            label().text(age).caption().color((110, 110, 120)),
                                        )
                                    })
                            }),
                    ),
            )
    }
}
