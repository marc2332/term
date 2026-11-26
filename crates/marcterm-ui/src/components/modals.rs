use std::path::PathBuf;

use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;

use crate::components::settings::SettingsModal;
use crate::components::worktree_archive::WorktreeArchiveModal;
use crate::session::RecentProject;
use crate::state::{AppAction, AppChannel, Modal, ProjectId};
use crate::workspace::current_backend;
use marcterm_projects::dir_name;

#[derive(PartialEq, Clone, Copy)]
pub struct ModalHost;

impl Component for ModalHost {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let modal = radio.read().modal.clone();
        let show_settings = matches!(&modal, Some(Modal::Settings));
        let show_add = matches!(&modal, Some(Modal::AddProject));
        let project_name = |id: ProjectId| {
            radio
                .read()
                .project(id)
                .map(|p| p.name.clone())
                .unwrap_or_default()
        };
        let archive = match &modal {
            Some(Modal::ConfirmArchive {
                project,
                paths,
                dirty,
            }) => Some(WorktreeArchiveModal {
                project: *project,
                paths: paths.clone(),
                dirty: dirty.clone(),
            }),
            _ => None,
        };
        let confirm = match modal {
            Some(Modal::ConfirmCloseProject(id)) => Some(ConfirmParams {
                title: "Close project",
                message: format!(
                    "Close {} and all of its tabs? Nothing on disk is affected.",
                    project_name(id)
                ),
                confirm: "Close",
                on_confirm: (move |()| {
                    radio.async_apply(AppAction::CloseProject { project_id: id });
                })
                .into(),
            }),
            _ => None,
        };
        rect()
            .child(SettingsModal {
                show: show_settings,
            })
            .child(AddProjectModal { show: show_add })
            .child(ConfirmModal { params: confirm })
            .maybe_child(archive)
    }
}

#[derive(PartialEq, Clone)]
struct ConfirmParams {
    title: &'static str,
    message: String,
    confirm: &'static str,
    on_confirm: EventHandler<()>,
}

#[derive(PartialEq, Clone)]
struct ConfirmModal {
    params: Option<ConfirmParams>,
}

impl ComponentOwned for ConfirmModal {
    fn render(self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);

        Popup::new()
            .on_close_request(move |_| radio.write_channel(AppChannel::Tabs).close_modal())
            .map(self.params, |el, params| {
                let on_confirm = params.on_confirm;
                el.child(PopupTitle::new(params.title.to_string()))
                    .child(
                        PopupContent::new().child(
                            label()
                                .text(params.message)
                                .body()
                                .color((150, 150, 150))
                                .max_lines(3),
                        ),
                    )
                    .child(
                        PopupButtons::new()
                            .child(
                                Button::new()
                                    .rounded_full()
                                    .on_press(move |_| {
                                        radio.write_channel(AppChannel::Tabs).close_modal()
                                    })
                                    .child("Cancel"),
                            )
                            .child(
                                Button::new()
                                    .filled()
                                    .rounded_full()
                                    .on_press(move |_| {
                                        on_confirm.call(());
                                        radio.write_channel(AppChannel::Tabs).close_modal();
                                    })
                                    .child(params.confirm),
                            ),
                    )
            })
    }
}

fn expand_home(path: &str) -> PathBuf {
    if current_backend().is_some() {
        return PathBuf::from(path);
    }
    if path == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

#[derive(PartialEq, Clone, Copy)]
struct AddProjectModal {
    show: bool,
}

impl Component for AddProjectModal {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let path = use_state(String::new);
        let error = radio.read().notice.clone();
        let recent = self.show.then(RecentProject::load_all).unwrap_or_default();

        let mut open = move |path: PathBuf| radio.async_apply(AppAction::OpenProject { path });

        let mut submit = move |value: String| {
            let value = value.trim();
            if !value.is_empty() {
                open(expand_home(value));
            }
        };

        Popup::new()
            .width(Size::window_percent(90.))
            .min_width(Size::px(0.))
            .max_width(Size::px(560.))
            .on_close_request(move |_| radio.write_channel(AppChannel::Tabs).close_modal())
            .maybe_child(
                self.show
                    .then(|| PopupTitle::new("Add Project".to_string())),
            )
            .maybe_child(self.show.then(|| {
                PopupContent::new()
                    .child(
                        rect()
                            .width(Size::fill())
                            .vertical()
                            .spacing(12.)
                            .child(
                                label()
                                    .text("Path to a git repository (any of its worktrees works).")
                                    .body()
                                    .color((150, 150, 150)),
                            )
                            .child(
                                rect()
                                    .width(Size::fill())
                                    .horizontal()
                                    .content(Content::flex())
                                    .cross_align(Alignment::Center)
                                    .spacing(8.)
                                    .child(
                                        Input::new(path)
                                            .flat()
                                            .rounded_full()
                                            .layout_variant(InputLayoutVariant::Expanded)
                                            .width(Size::flex(1.))
                                            .placeholder("~/Projects/myproject")
                                            .auto_focus(true)
                                            .on_submit(submit),
                                    ),
                            )
                            .maybe(!recent.is_empty(), |el| {
                                el.child(
                                    label()
                                        .text("Recent projects")
                                        .caption()
                                        .color((150, 150, 150)),
                                )
                                .child(
                                    rect().width(Size::fill()).vertical().spacing(2.).children(
                                        recent.into_iter().map(|project| RecentProjectRow {
                                            root: project.root,
                                            on_open: open.into(),
                                        }),
                                    ),
                                )
                            }),
                    )
                    .maybe_child(error.as_deref().map(|error| {
                        label()
                            .text(error.to_string())
                            .body()
                            .color((235, 100, 100))
                            .max_lines(3)
                    }))
            }))
            .maybe_child(self.show.then(|| {
                PopupButtons::new()
                    .child(
                        Button::new()
                            .rounded_full()
                            .on_press(move |_| radio.write_channel(AppChannel::Tabs).close_modal())
                            .child("Cancel"),
                    )
                    .child(
                        Button::new()
                            .filled()
                            .rounded_full()
                            .on_press(move |_| submit(path.read().clone()))
                            .child("Add"),
                    )
            }))
    }
}

#[derive(PartialEq, Clone)]
struct RecentProjectRow {
    root: PathBuf,
    on_open: EventHandler<PathBuf>,
}

impl ComponentOwned for RecentProjectRow {
    fn render(self) -> impl IntoElement {
        let root = self.root;
        let on_open = self.on_open;

        Button::new()
            .flat()
            .width(Size::fill())
            .rounded_lg()
            .hover_background(Color::from_argb(120, 80, 78, 86))
            .color((200, 200, 200))
            .child(
                rect()
                    .width(Size::fill())
                    .horizontal()
                    .spacing(8.)
                    .content(Content::flex())
                    .cross_align(Alignment::Center)
                    .child(
                        SvgViewer::new(lucide::folder_git_2())
                            .width(Size::px(14.))
                            .height(Size::px(14.))
                            .stroke((150, 150, 150)),
                    )
                    .child(label().text(dir_name(&root)).color((220, 220, 220)))
                    .child(
                        OverflowedContent::new()
                            .width(Size::flex(1.))
                            .height(Size::auto())
                            .child(
                                label()
                                    .text(root.display().to_string())
                                    .caption()
                                    .color((120, 120, 120))
                                    .max_lines(1),
                            ),
                    ),
            )
            .on_press(move |_| on_open.call(root.clone()))
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.root)
    }
}
