use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;
use freya_gestures::LongPress;

use crate::shell::chrome::menu::menu_item;
use crate::shell::chrome::rename::use_rename;
use crate::shell::workspace::tab_bar::menus::show_sidebar_menu;
use crate::shell::workspace::tab_bar::{LEADING_INSET, TRAILING_INSET};
use marcterm_ui::WorkspaceRow;
use marcterm_ui::state::{AppAction, AppChannel, AppRadio, AppState, ProjectId};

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
                let on_ungroup = move || {
                    target.dissolve(&mut radio, &dissolve_target);
                };

                let on_rename = move || {
                    rename.begin(rename_target.clone());
                };

                show_sidebar_menu(
                    Menu::new()
                        .child(menu_item(
                            SvgViewer::new(lucide::pencil()),
                            "Rename",
                            on_rename,
                        ))
                        .child(menu_item(
                            SvgViewer::new(lucide::folder_minus()),
                            "Ungroup",
                            on_ungroup,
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
                .padding((0., TRAILING_INSET, 0., LEADING_INSET))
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
                        .font_size(WorkspaceRow::WORKTREE_TITLE_SIZE)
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

        let touch_menu = open_menu.clone();
        let on_pointer_down = move |event: Event<PointerEventData>| {
            if let PointerEventData::Mouse(mouse) = event.data()
                && mouse.button == Some(MouseButton::Right)
            {
                open_menu.call(true);
            }
        };

        let on_press = move |_: Event<PressEventData>| {
            if rename.is_editing_untracked() {
                return;
            }
            target.toggle(&mut radio.write(), &name);
        };

        let on_long_press = move |_| touch_menu.call(false);

        LongPress::new(on_long_press)
            .enabled(!self.compact && !is_editing)
            .height(Size::px(28.))
            .child(
                Button::new()
                    .width(Size::fill())
                    .flat()
                    .height(Size::px(28.))
                    .compact()
                    .color((150, 150, 150))
                    .maybe(!self.compact, |el| el.on_pointer_down(on_pointer_down))
                    .on_press(on_press)
                    .child(content),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.identity())
    }
}
