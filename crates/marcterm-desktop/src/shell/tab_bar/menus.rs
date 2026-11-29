use std::path::PathBuf;
use std::time::Duration;

use freya::icons::lucide;
use freya::prelude::*;
use marcterm_projects::Worktree;

use freya::radio::RadioAsyncReducer;
use marcterm_ui::state::{AppAction, AppRadio, ArchiveWorktrees, Modal, ProjectId, TabId};

pub(crate) fn menu_item(
    icon: SvgViewer,
    text: impl Into<String>,
    mut action: impl FnMut() + 'static,
) -> MenuButton {
    let text = text.into();
    let on_press = move |e: Event<PressEventData>| {
        e.stop_propagation();
        e.prevent_default();
        ContextMenu::close();
        action();
    };

    MenuButton::new()
        .on_press(on_press)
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
    let on_copy_path = move || {
        Clipboard::set_text_deferred(path.display().to_string());
    };

    menu_item(SvgViewer::new(lucide::copy()), "Copy path", on_copy_path)
}

pub(crate) fn show_sidebar_menu(menu: Menu, from_down: bool) {
    if from_down {
        ContextMenu::open_from_down(menu);
    } else {
        ContextMenu::open(menu);
    }
}

fn archive_worktrees_menu(radio: AppRadio, id: ProjectId) -> SubMenu {
    let on_2_weeks_and_no_changes = move || {
        AppAction::ArchiveWorktrees {
            project: id,
            criteria: ArchiveWorktrees::InactiveClean(Duration::from_secs(2 * 7 * 24 * 60 * 60)),
        }
        .dispatch(radio);
    };

    let on_have_closed_prs = move || {
        AppAction::ArchiveWorktrees {
            project: id,
            criteria: ArchiveWorktrees::Closed,
        }
        .dispatch(radio);
    };

    let on_have_been_merged = move || {
        AppAction::ArchiveWorktrees {
            project: id,
            criteria: ArchiveWorktrees::Merged,
        }
        .dispatch(radio);
    };

    SubMenu::new()
        .label(menu_label(
            SvgViewer::new(lucide::archive()),
            "Archive worktrees",
        ))
        .child(menu_item(
            SvgViewer::new(lucide::git_merge()),
            "Have been merged",
            on_have_been_merged,
        ))
        .child(menu_item(
            SvgViewer::new(lucide::git_pull_request_closed()),
            "Have closed PRs",
            on_have_closed_prs,
        ))
        .child(
            SubMenu::new()
                .label(menu_label(SvgViewer::new(lucide::moon()), "Are inactive"))
                .child(menu_item(
                    SvgViewer::new(lucide::archive()),
                    "2 weeks and no changes",
                    on_2_weeks_and_no_changes,
                ))
                .children([2, 4, 8, 16].into_iter().map(|weeks| {
                    let on_activate = move || {
                        AppAction::ArchiveWorktrees {
                            project: id,
                            criteria: ArchiveWorktrees::Inactive(Duration::from_secs(
                                weeks * 7 * 24 * 60 * 60,
                            )),
                        }
                        .dispatch(radio);
                    };

                    menu_item(
                        SvgViewer::new(lucide::archive()),
                        format!("{weeks} weeks"),
                        on_activate,
                    )
                })),
        )
}

pub(crate) fn project_menu(mut radio: AppRadio, id: ProjectId) -> Menu {
    let root = radio.read().project(id).map(|project| project.root.clone());
    let on_close_project = move || {
        radio.write().modal = Some(Modal::ConfirmCloseProject(id));
    };

    let on_sleep_old_worktrees = move || {
        radio.async_apply(AppAction::SleepOldWorktrees { project: id });
    };

    let on_refresh = move || {
        AppAction::RefreshWorktrees {
            project: id,
            forced: true,
        }
        .dispatch(radio);
    };

    Menu::new()
        .map(root, |el, root| el.child(copy_path_item(root)))
        .child(menu_item(
            SvgViewer::new(lucide::refresh_cw()),
            "Refresh",
            on_refresh,
        ))
        .child(menu_item(
            SvgViewer::new(lucide::moon()),
            "Sleep old worktrees",
            on_sleep_old_worktrees,
        ))
        .child(archive_worktrees_menu(radio, id))
        .child(menu_item(
            SvgViewer::new(lucide::x()),
            "Close project",
            on_close_project,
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
            let on_open_on_github = move || {
                Platform::get().open_url(url.clone());
            };

            el.child(menu_item(
                SvgViewer::new(lucide::external_link()),
                "Open on GitHub",
                on_open_on_github,
            ))
        })
        .map(tab_id, |el, tab_id| {
            let on_sleep = move || {
                radio.async_apply(AppAction::CloseTab { tab_id });
            };

            el.child(menu_item(SvgViewer::new(lucide::moon()), "Sleep", on_sleep))
        })
        .maybe(!is_main, |el| {
            let on_new_group = {
                let name = worktree.name.clone();
                move || {
                    radio.async_apply(AppAction::CreateWorktreeGroup {
                        project: project_id,
                        name: name.clone(),
                    });
                }
            };

            el.maybe(in_group, |el| {
                let name = worktree.name.clone();
                let on_remove_from_group = move || {
                    radio.async_apply(AppAction::RemoveWorktreeFromGroup {
                        project: project_id,
                        name: name.clone(),
                    });
                };

                el.child(menu_item(
                    SvgViewer::new(lucide::folder_minus()),
                    "Remove from group",
                    on_remove_from_group,
                ))
            })
            .child(menu_item(
                SvgViewer::new(lucide::folder_plus()),
                "New group",
                on_new_group,
            ))
        })
        .maybe(!is_main, |el| {
            let path = worktree.path.clone();
            let on_archive = move || {
                AppAction::RemoveWorktrees {
                    project: project_id,
                    paths: vec![path.clone()],
                    force: false,
                }
                .dispatch(radio);
            };

            el.child(menu_item(
                SvgViewer::new(lucide::archive()),
                "Archive",
                on_archive,
            ))
        })
}
