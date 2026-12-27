use freya::prelude::*;
use freya::radio::*;

use crate::state::{AppAction, AppChannel, Modal};
use crate::workspace::projects::add::AddProjectModal;
use crate::workspace::projects::archive::WorktreeArchiveModal;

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
