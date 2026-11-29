use std::path::PathBuf;

use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;

use crate::components::worktree_archive::WorktreeArchiveModal;
use crate::session::RecentProject;
use crate::state::{AppAction, AppChannel, Modal};
use crate::workspace::current_backend;
use marcterm_projects::dir_name;

#[derive(PartialEq, Clone, Copy)]
pub struct ModalHost;

impl Component for ModalHost {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let state = radio.read();
        let show_add = matches!(state.modal, Some(Modal::AddProject));
        let archive = match &state.modal {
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
        let confirm = match state.modal {
            Some(Modal::ConfirmCloseProject(id)) => Some(ConfirmParams {
                title: "Close project",
                message: format!(
                    "Close {} and all of its tabs? Nothing on disk is affected.",
                    state
                        .project(id)
                        .map_or("", |project| project.name.as_str())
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

        let on_close_request = move |_| radio.write().close_modal();
        let on_cancel = move |_| radio.write().close_modal();
        let Some(params) = self.params else {
            return Popup::new().on_close_request(on_close_request);
        };
        let on_confirm = move |_| {
            params.on_confirm.call(());
            radio.write().close_modal();
        };

        Popup::new()
            .on_close_request(on_close_request)
            .child(PopupTitle::new(params.title.to_string()))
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
                            .on_press(on_cancel)
                            .child("Cancel"),
                    )
                    .child(
                        Button::new()
                            .filled()
                            .rounded_full()
                            .on_press(on_confirm)
                            .child(params.confirm),
                    ),
            )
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

        let mut open = move |path: PathBuf| radio.async_apply(AppAction::OpenProject { path });

        let mut submit = move |value: String| {
            let value = value.trim();
            if !value.is_empty() {
                open(expand_home(value));
            }
        };

        let on_add = move |_: Event<PressEventData>| submit(path.peek().clone());
        let on_cancel = move |_: Event<PressEventData>| radio.write().close_modal();
        let on_close_request = move |_| radio.write().close_modal();

        let error = radio.read().notice.clone();
        let recent = self.show.then(RecentProject::load_all).unwrap_or_default();

        Popup::new()
            .width(Size::window_percent(90.))
            .min_width(Size::px(0.))
            .max_width(Size::px(560.))
            .on_close_request(on_close_request)
            .maybe(self.show, |el| {
                el.child(PopupTitle::new("Add Project".to_string()))
                    .child(PopupContent::new()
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
                    )
                    .child(PopupButtons::new()
                    .child(
                        Button::new()
                            .rounded_full()
                            .on_press(on_cancel)
                            .child("Cancel"),
                    )
                    .child(
                        Button::new()
                            .filled()
                            .rounded_full()
                            .on_press(on_add)
                            .child("Add"),
                    ))
            })
    }
}

#[derive(PartialEq, Clone)]
struct RecentProjectRow {
    root: PathBuf,
    on_open: EventHandler<PathBuf>,
}

impl ComponentOwned for RecentProjectRow {
    fn render(self) -> impl IntoElement {
        let title = dir_name(&self.root);
        let path = self.root.display().to_string();
        let on_press = move |_| self.on_open.call(self.root.clone());

        Button::new()
            .flat()
            .width(Size::fill())
            .rounded_lg()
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
                    .child(label().text(title).color((220, 220, 220)))
                    .child(
                        OverflowedContent::new()
                            .width(Size::flex(1.))
                            .height(Size::auto())
                            .child(
                                label()
                                    .text(path)
                                    .caption()
                                    .color((120, 120, 120))
                                    .max_lines(1),
                            ),
                    ),
            )
            .on_press(on_press)
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.root)
    }
}
