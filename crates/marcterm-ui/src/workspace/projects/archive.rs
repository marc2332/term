use std::path::PathBuf;

use freya::prelude::*;
use freya::radio::use_radio;

use crate::state::{AppAction, AppChannel, ProjectId};

#[derive(PartialEq, Clone)]
pub(crate) struct WorktreeArchiveModal {
    pub project: ProjectId,
    pub paths: Vec<PathBuf>,
    pub dirty: Vec<PathBuf>,
}

impl Component for WorktreeArchiveModal {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let project = self.project;
        let paths = self.paths.clone();
        let on_press = move |_| {
            radio.write().close_modal();
            AppAction::RemoveWorktrees {
                project,
                paths: paths.clone(),
                force: true,
            }
            .dispatch(radio);
        };

        let on_cancel = move |_| radio.write().close_modal();

        let on_close_request = move |_| radio.write().close_modal();

        Popup::new()
            .width(Size::window_percent(90.))
            .max_width(Size::px(560.))
            .on_close_request(on_close_request)
            .child(PopupTitle::new("Archive worktrees with changes?".to_string()))
            .child(PopupContent::new().child(
                rect().spacing(12.)
                    .child("Archiving removes the selected worktree directories and closes their terminals. Branches are kept.")
                    .child("Continuing discards uncommitted changes and untracked files in the selected worktrees, including inside submodules.")
                    .child(ScrollView::new().height(Size::px(180.)).child(
                        rect().spacing(4.).children(self.dirty.iter().map(|path| {
                            label().text(path.display().to_string())
                        })),
                    )),
            ))
            .child(PopupButtons::new()
                .child(Button::new().on_press(on_cancel).child("Cancel"))
                .child(Button::new().filled().on_press(on_press).child("Archive and discard changes")),
            )
    }
}
