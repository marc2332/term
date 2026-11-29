use std::path::PathBuf;

use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;
use freya::router::RouterContext;
use freya_page::Page;
use marcterm_ui::state::{AppAction, AppChannel};

use crate::shell::{action_content, top_bar::TopBar};

#[derive(PartialEq)]
pub(in crate::shell) struct AddProject;

impl Component for AddProject {
    fn render(&self) -> impl IntoElement {
        let path = use_state(String::new);
        let radio = use_radio(AppChannel::Tabs);

        let on_submit = move |value: String| {
            let value = value.trim();
            if !value.is_empty() {
                AppAction::AddProject {
                    path: PathBuf::from(value),
                }
                .dispatch(radio);
                RouterContext::get().go_back();
            }
        };

        let on_add = move |_| on_submit(path.peek().clone());
        let on_back = |_| RouterContext::get().go_back();

        Page::new(
            rect()
                .width(Size::fill())
                .padding(12.)
                .spacing(10.)
                .child("Enter a repository path on the server.")
                .child(
                    Input::new(path)
                        .width(Size::fill())
                        .placeholder("Path to git repository")
                        .on_submit(on_submit),
                )
                .child(
                    Button::new()
                        .filled()
                        .on_press(on_add)
                        .child(action_content(lucide::folder_plus(), "Add")),
                ),
        )
        .scroll_body(true)
        .header(TopBar::new("Add Project").back(on_back))
    }
}
