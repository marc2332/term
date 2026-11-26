use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use freya::radio::*;

use std::path::PathBuf;

use crate::remote::DevicePicker;
use crate::session::RecentProject;
use crate::state::{AppAction, AppChannel, Modal};
use crate::workspace::current_backend;
use marcterm_projects::dir_name;

#[derive(PartialEq, Clone, Copy)]
pub struct Welcome;

impl Component for Welcome {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let recent = use_state(|| {
            RecentProject::load_all()
                .into_iter()
                .map(|project| (project.root, true))
                .collect::<Vec<(PathBuf, bool)>>()
        });

        rect().expanded().center().child(
            rect()
                .width(Size::fill())
                .max_width(Size::px(520.))
                .height(Size::percent(80.))
                .child(
                    ScrollView::new().expanded().child(
                        rect()
                            .width(Size::fill())
                            .padding(12.)
                            .vertical()
                            .spacing(20.)
                            .child(label().text("marcterm").title().color((230, 230, 230)))
                            .child(
                                rect()
                                    .width(Size::fill())
                                    .horizontal()
                                    .cross_align(Alignment::Center)
                                    .content(Content::wrap_spacing(8.))
                                    .spacing(8.)
                                    .child(welcome_button(
                                        SvgViewer::new(lucide::folder_plus()),
                                        "Open Project",
                                        false,
                                        true,
                                        move |_| {
                                            radio.write_channel(AppChannel::Tabs).modal =
                                                Some(Modal::AddProject);
                                        },
                                    ))
                                    .child(welcome_button(
                                        SvgViewer::new(lucide::terminal()),
                                        "New Terminal",
                                        true,
                                        true,
                                        move |_| {
                                            radio.async_apply(AppAction::OpenPlainTab {
                                                project: None,
                                            })
                                        },
                                    ))
                                    .maybe(current_backend().is_some(), |el| {
                                        el.child(DevicePicker::Standard)
                                    }),
                            )
                            .maybe(!recent.read().is_empty(), |el| {
                                el.child(section_title("Recent projects")).child(
                                    rect().width(Size::fill()).vertical().spacing(2.).children(
                                        recent
                                            .read()
                                            .iter()
                                            .map(|(root, exists)| RecentProjectRow {
                                                root: root.clone(),
                                                exists: *exists,
                                                recent,
                                            })
                                            .map(IntoElement::into_element),
                                    ),
                                )
                            }),
                    ),
                ),
        )
    }
}

pub(crate) fn welcome_button(
    icon: SvgViewer,
    text: &'static str,
    flat: bool,
    enabled: bool,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    Button::new()
        .maybe(flat, |el| el.flat())
        .enabled(enabled)
        .on_press(on_press)
        .ripple()
        .color((230, 230, 230))
        .child(
            rect()
                .horizontal()
                .spacing(6.)
                .cross_align(Alignment::Center)
                .child(
                    icon.width(Size::px(16.))
                        .height(Size::px(16.))
                        .stroke((220, 220, 220)),
                )
                .child(text),
        )
}

fn section_title(text: &'static str) -> impl IntoElement {
    label().text(text).caption().color((120, 120, 120))
}

pub fn remove_button(
    stroke: impl Into<Color>,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    let stroke = stroke.into();
    Button::new()
        .flat()
        .width(Size::px(22.))
        .height(Size::px(22.))
        .compact()
        .rounded_full()
        .on_press(on_press)
        .child(
            SvgViewer::new(lucide::x())
                .width(Size::px(14.))
                .height(Size::px(14.))
                .stroke(stroke),
        )
}

#[derive(PartialEq, Clone)]
struct RecentProjectRow {
    root: PathBuf,
    exists: bool,
    recent: State<Vec<(PathBuf, bool)>>,
}

impl Component for RecentProjectRow {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let root = self.root.clone();
        let mut recent = self.recent;
        let exists = self.exists;
        let name = dir_name(&root);

        let open = {
            let project_root = root.clone();
            move |_: Event<PressEventData>| {
                radio.async_apply(AppAction::OpenProject {
                    path: project_root.clone(),
                });
            }
        };

        let remove = move |event: Event<PressEventData>| {
            event.stop_propagation();
            RecentProject::remove(&root);
            recent
                .write()
                .retain(|(project_root, _)| project_root != &root);
        };

        Button::new()
            .flat()
            .width(Size::fill())
            .rounded_lg()
            .hover_background(Color::from_argb(120, 80, 78, 86))
            .on_press(open)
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
                            .stroke(if exists {
                                Color::from((150, 150, 150))
                            } else {
                                Color::from((90, 90, 90))
                            }),
                    )
                    .child(
                        label()
                            .text(if exists {
                                name
                            } else {
                                format!("{name} (missing)")
                            })
                            .body()
                            .color(if exists {
                                Color::from((220, 220, 220))
                            } else {
                                Color::from((120, 120, 120))
                            }),
                    )
                    .child(
                        OverflowedContent::new()
                            .width(Size::flex(1.))
                            .height(Size::auto())
                            .child(
                                label()
                                    .text(self.root.display().to_string())
                                    .caption()
                                    .color((120, 120, 120))
                                    .max_lines(1),
                            ),
                    )
                    .child(remove_button((150, 150, 150), remove)),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.root)
    }
}
