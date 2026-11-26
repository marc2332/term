use std::path::PathBuf;
use std::time::Duration;

use freya::icons::lucide;
use freya::prelude::*;
use marcterm_projects::Worktree;

use crate::state::{AppAction, AppRadio, ArchiveWorktrees, Modal, ProjectId, TabId};
use freya::radio::RadioAsyncReducer;

pub(crate) fn menu_item(
    icon: SvgViewer,
    text: impl Into<String>,
    mut action: impl FnMut() + 'static,
) -> MenuButton {
    let text = text.into();
    MenuButton::new()
        .on_press(move |e: Event<PressEventData>| {
            e.stop_propagation();
            e.prevent_default();
            ContextMenu::close();
            action();
        })
        .child(menu_label(icon, text))
}

pub(crate) fn menu_separator(color: Color) -> impl IntoElement {
    rect()
        .width(Size::fill_minimum())
        .height(Size::px(1.))
        .margin((5., 10.))
        .background(color)
}

fn menu_label(icon: SvgViewer, text: impl Into<String>) -> impl IntoElement {
    rect()
        .horizontal()
        .spacing(8.)
        .cross_align(Alignment::Center)
        .child(icon.width(Size::px(14.)).height(Size::px(14.)))
        .child(text.into())
}

pub(crate) fn copy_path_item(path: PathBuf) -> MenuButton {
    menu_item(SvgViewer::new(lucide::copy()), "Copy path", move || {
        Clipboard::set_text_deferred(path.display().to_string());
    })
}

pub(crate) fn show_sidebar_menu(menu: Menu, from_down: bool) {
    if from_down {
        ContextMenu::open_from_down(menu);
    } else {
        ContextMenu::open(menu);
    }
}

fn archive_worktrees_menu(radio: AppRadio, id: ProjectId) -> SubMenu {
    SubMenu::new()
        .label(menu_label(
            SvgViewer::new(lucide::archive()),
            "Archive worktrees",
        ))
        .child(menu_item(
            SvgViewer::new(lucide::git_merge()),
            "Have been merged",
            move || {
                AppAction::ArchiveWorktrees {
                    project: id,
                    criteria: ArchiveWorktrees::Merged,
                }
                .dispatch(radio);
            },
        ))
        .child(menu_item(
            SvgViewer::new(lucide::git_pull_request_closed()),
            "Have closed PRs",
            move || {
                AppAction::ArchiveWorktrees {
                    project: id,
                    criteria: ArchiveWorktrees::Closed,
                }
                .dispatch(radio);
            },
        ))
        .child(
            SubMenu::new()
                .label(menu_label(SvgViewer::new(lucide::moon()), "Are inactive"))
                .child(menu_item(
                    SvgViewer::new(lucide::archive()),
                    "2 weeks and no changes",
                    move || {
                        AppAction::ArchiveWorktrees {
                            project: id,
                            criteria: ArchiveWorktrees::InactiveClean(Duration::from_secs(
                                2 * 7 * 24 * 60 * 60,
                            )),
                        }
                        .dispatch(radio);
                    },
                ))
                .children([2, 4, 8, 16].into_iter().map(|weeks| {
                    menu_item(
                        SvgViewer::new(lucide::archive()),
                        format!("{weeks} weeks"),
                        move || {
                            AppAction::ArchiveWorktrees {
                                project: id,
                                criteria: ArchiveWorktrees::Inactive(Duration::from_secs(
                                    weeks * 7 * 24 * 60 * 60,
                                )),
                            }
                            .dispatch(radio);
                        },
                    )
                })),
        )
}

pub(crate) fn project_menu(mut radio: AppRadio, id: ProjectId) -> Menu {
    let root = radio.read().project(id).map(|project| project.root.clone());
    Menu::new()
        .map(root, |el, root| el.child(copy_path_item(root)))
        .child(menu_item(
            SvgViewer::new(lucide::refresh_cw()),
            "Refresh",
            move || {
                AppAction::RefreshWorktrees {
                    project: id,
                    forced: true,
                }
                .dispatch(radio);
            },
        ))
        .child(menu_item(
            SvgViewer::new(lucide::moon()),
            "Sleep old worktrees",
            move || {
                radio.async_apply(AppAction::SleepOldWorktrees { project: id });
            },
        ))
        .child(archive_worktrees_menu(radio, id))
        .child(menu_item(
            SvgViewer::new(lucide::x()),
            "Close project",
            move || {
                radio.write().modal = Some(Modal::ConfirmCloseProject(id));
            },
        ))
}

pub(crate) fn worktree_menu(
    mut radio: AppRadio,
    project_id: ProjectId,
    worktree: &Worktree,
    is_main: bool,
    tab_id: Option<TabId>,
) -> Menu {
    let in_group = radio
        .read()
        .project(project_id)
        .is_some_and(|project| project.group_of(&worktree.name).is_some());
    Menu::new()
        .child(copy_path_item(worktree.path.clone()))
        .map(worktree.pull_request.as_ref(), |el, pull_request| {
            let url = pull_request.url.clone();
            el.child(menu_item(
                SvgViewer::new(lucide::external_link()),
                "Open on GitHub",
                move || {
                    let _ = open::that(&url);
                },
            ))
        })
        .map(tab_id, |el, tab_id| {
            el.child(menu_item(
                SvgViewer::new(lucide::moon()),
                "Sleep",
                move || {
                    radio.async_apply(AppAction::CloseTab { tab_id });
                },
            ))
        })
        .maybe(!is_main, |el| {
            el.maybe(in_group, |el| {
                let name = worktree.name.clone();
                el.child(menu_item(
                    SvgViewer::new(lucide::folder_minus()),
                    "Remove from group",
                    move || {
                        radio.async_apply(AppAction::RemoveWorktreeFromGroup {
                            project: project_id,
                            name: name.clone(),
                        });
                    },
                ))
            })
            .child(menu_item(
                SvgViewer::new(lucide::folder_plus()),
                "New group",
                {
                    let name = worktree.name.clone();
                    move || {
                        radio.async_apply(AppAction::CreateWorktreeGroup {
                            project: project_id,
                            name: name.clone(),
                        });
                    }
                },
            ))
        })
        .maybe(!is_main, |el| {
            let path = worktree.path.clone();
            el.child(menu_item(
                SvgViewer::new(lucide::archive()),
                "Archive",
                move || {
                    AppAction::RemoveWorktrees {
                        project: project_id,
                        paths: vec![path.clone()],
                        force: false,
                    }
                    .dispatch(radio);
                },
            ))
        })
}
