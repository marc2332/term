use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;

use crate::components::app::WorkspaceViewport;
use crate::components::tab_bar::menus::{menu_item, show_sidebar_menu};
use crate::components::tab_bar::rename::use_rename;
use crate::gestures::LongPress;
use crate::state::{AppAction, AppChannel, AppRadio, AppState, ProjectId};

#[derive(PartialEq, Clone, Copy)]
pub(crate) enum GroupTarget {
    Worktrees(ProjectId),
    Tabs(Option<ProjectId>),
}

impl GroupTarget {
    fn rename(self, radio: &mut AppRadio, name: &str, new_name: String) {
        let action = match self {
            Self::Worktrees(project) => AppAction::RenameWorktreeGroup {
                project,
                name: name.to_owned(),
                new_name,
            },
            Self::Tabs(project) => AppAction::RenameTabGroup {
                project,
                name: name.to_owned(),
                new_name: Some(new_name),
            },
        };
        radio.async_apply(action);
    }

    fn dissolve(self, radio: &mut AppRadio, name: &str) {
        let action = match self {
            Self::Worktrees(project) => AppAction::DissolveWorktreeGroup {
                project,
                name: name.to_owned(),
            },
            Self::Tabs(project) => AppAction::RenameTabGroup {
                project,
                name: name.to_owned(),
                new_name: None,
            },
        };
        radio.async_apply(action);
    }

    fn toggle(self, state: &mut AppState, name: &str) {
        match self {
            Self::Worktrees(project_id) => state.toggle_worktree_group(project_id, name),
            Self::Tabs(container) => state.toggle_tab_group(container, name),
        }
    }
}

/// Collapsible header for a named group of worktrees or tabs.
#[derive(PartialEq, Clone)]
pub(crate) struct GroupRow {
    pub(crate) target: GroupTarget,
    pub(crate) name: String,
    pub(crate) index: usize,
    pub(crate) collapsed: bool,
    pub(crate) count: usize,
    pub(crate) compact: bool,
}

impl GroupRow {
    /// Stable portal and diff identity for this group within its container.
    pub(crate) fn identity(&self) -> String {
        let container = match self.target {
            GroupTarget::Worktrees(project_id) => format!("worktrees-{}", project_id.0),
            GroupTarget::Tabs(Some(project_id)) => format!("tabs-{}", project_id.0),
            GroupTarget::Tabs(None) => "loose".to_string(),
        };
        format!("group-{container}-{}", self.name)
    }
}

impl Component for GroupRow {
    fn render(&self) -> impl IntoElement {
        let target = self.target;
        let name = self.name.clone();
        let collapsed = self.collapsed;
        let mut radio = use_radio(AppChannel::Tabs);
        let mobile = use_hook(WorkspaceViewport::get).compact;
        let rename = use_rename({
            let name = name.clone();
            move |new_name| target.rename(&mut radio, &name, new_name)
        });
        let is_editing = rename.is_editing();
        let chevron = if collapsed {
            lucide::chevron_right()
        } else {
            lucide::chevron_down()
        };

        let open_menu: EventHandler<bool> = {
            let name = name.clone();
            (move |from_down: bool| {
                let rename_target = name.clone();
                let dissolve_target = name.clone();
                show_sidebar_menu(
                    Menu::new()
                        .child(menu_item(
                            SvgViewer::new(lucide::pencil()),
                            "Rename",
                            move || {
                                rename.begin(rename_target.clone());
                            },
                        ))
                        .child(menu_item(
                            SvgViewer::new(lucide::folder_minus()),
                            "Ungroup",
                            move || {
                                target.dissolve(&mut radio, &dissolve_target);
                            },
                        )),
                    from_down,
                );
            })
            .into()
        };

        let content = if self.compact {
            rect().expanded().center().child(
                SvgViewer::new(lucide::folder())
                    .width(Size::px(14.))
                    .height(Size::px(14.))
                    .stroke((150, 150, 150)),
            )
        } else {
            rect()
                .width(Size::fill())
                .horizontal()
                .theme_font_size(TextRole::Control)
                .content(Content::flex())
                .cross_align(Alignment::Center)
                .spacing(6.)
                .child(
                    rect().width(Size::px(28.)).center().child(
                        SvgViewer::new(chevron)
                            .width(Size::px(14.))
                            .height(Size::px(14.))
                            .stroke((150, 150, 150)),
                    ),
                )
                .child(if is_editing {
                    rename.input().into_element()
                } else {
                    label()
                        .text(name.clone())
                        .width(Size::flex(1.))
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .into_element()
                })
                .maybe(!is_editing, |el| {
                    el.child(
                        label()
                            .text(format!("{}", self.count))
                            .caption()
                            .color((110, 110, 110)),
                    )
                })
        };

        LongPress::new({
            let open_menu = open_menu.clone();
            move |_| open_menu.call(false)
        })
        .enabled(!is_editing)
        .height(if mobile { Size::auto() } else { Size::px(28.) })
        .child(
            Button::new()
                .width(Size::fill())
                .flat()
                .maybe(!mobile, |el| el.height(Size::px(28.)).compact())
                .color((150, 150, 150))
                .on_pointer_down(move |event: Event<PointerEventData>| {
                    if let PointerEventData::Mouse(mouse) = event.data()
                        && mouse.button == Some(MouseButton::Right)
                    {
                        open_menu.call(true);
                    }
                })
                .on_press(move |_: Event<PressEventData>| {
                    if rename.is_editing_untracked() {
                        return;
                    }
                    target.toggle(&mut radio.write(), &name);
                })
                .child(content),
        )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.identity())
    }
}
