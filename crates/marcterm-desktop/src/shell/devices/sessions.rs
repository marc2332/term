use std::time::{Duration, SystemTime};

use freya::icons::lucide;
use freya::prelude::*;
use freya_gestures::LongPress;
use marcterm_ui::remote::ClientContext;

use crate::shell::{
    chrome::{
        menu::{menu_item, menu_separator},
        rename::use_rename,
        welcome_button,
    },
    devices::{ClientNavigation, DeviceHome, switcher::DevicePicker},
};

#[derive(PartialEq)]
pub(in crate::shell) struct SessionsPage;

impl Component for SessionsPage {
    fn render(&self) -> impl IntoElement {
        let context = use_hook(ClientContext::get);

        if context
            .read()
            .current()
            .is_some_and(|device| device.connection.is_some())
        {
            SessionHome { context }.into_element()
        } else {
            DeviceHome.into_element()
        }
    }
}

#[derive(PartialEq)]
struct SessionHome {
    context: ClientContext,
}

impl Component for SessionHome {
    fn render_key(&self) -> DiffKey {
        self.context
            .peek()
            .current()
            .map(|device| DiffKey::from(&device.profile.id))
            .unwrap_or(DiffKey::None)
    }

    fn render(&self) -> impl IntoElement {
        let navigation = use_hook(ClientNavigation::get);
        let mut busy = use_state(|| false);
        let mut error = use_state(|| None::<String>);
        let mut removal = use_state(|| None::<(String, String)>);

        let context = self.context;
        let model = context.read();
        let Some(device) = model.current() else {
            return rect().into_element();
        };
        let id = device.profile.id.clone();
        let remove_device_id = id.clone();

        let on_new = move |_| {
            let id = id.clone();
            busy.set(true);
            let current = navigation.session_guard();
            spawn(async move {
                error.set(context.new_session(id, current).await.err());
                busy.set(false);
            });
        };
        let on_close_request = move |_| {
            if !*busy.peek() {
                removal.set(None);
            }
        };
        let on_cancel = move |_| removal.set(None);
        let on_remove = move |_| {
            let Some((id, _)) = &*removal.peek() else {
                return;
            };
            let id = id.clone();
            let device_id = remove_device_id.clone();
            busy.set(true);
            spawn(async move {
                error.set(context.remove_session(device_id, &id).await.err());
                busy.set(false);
                removal.set(None);
            });
        };

        let now = SystemTime::now();
        let enabled = !*busy.read();

        rect()
            .expanded()
            .center()
            .child(
                rect()
                    .position(Position::new_global())
                    .child(ContextMenuViewer::new()),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .max_width(Size::px(640.))
                    .height(Size::percent(80.))
                    .child(
                        ScrollView::new().expanded().child(
                            rect()
                                .width(Size::fill())
                                .padding(12.)
                                .spacing(20.)
                                .child(DevicePicker::Standard)
                                .child(
                                    rect()
                                        .width(Size::fill())
                                        .horizontal()
                                        .cross_align(Alignment::Center)
                                        .main_align(Alignment::SpaceBetween)
                                        .child(
                                            label().text("Sessions").subtitle(),
                                        )
                                        .child(welcome_button(
                                            SvgViewer::new(lucide::plus()),
                                            "New workspace",
                                            true,
                                            enabled,
                                            on_new,
                                        )),
                                )
                                .maybe(device.sessions.is_empty(), |el| {
                                    el.child("No sessions yet.")
                                })
                                .child(rect().width(Size::fill()).spacing(2.).children(
                                    device.sessions.iter().map(|session| SessionRow {
                                        context,
                                        device_id: device.profile.id.clone(),
                                        id: session.id.clone(),
                                        name: session.name.clone(),
                                        age: session.age_at(now).map(SessionRow::format_age),
                                        busy,
                                        error,
                                        removal,
                                    }),
                                ))
                                .map(error.read().clone(), |el, message| el.child(message)),
                        ),
                    ),
            )
            .map(removal.read().as_ref(), |el, (_, name)| {
                el.child(
                    Popup::new()
                        .width(Size::window_percent(90.))
                        .max_width(Size::px(420.))
                        .on_close_request(on_close_request)
                        .child(PopupTitle::new("Remove session?".to_owned()))
                        .child(PopupContent::new().child(format!(
                            "Remove {name}? This permanently deletes the saved session and stops its terminals. Project files are kept."
                        )))
                        .child(
                            PopupButtons::new()
                                .child(Button::new().enabled(enabled).on_press(on_cancel).child("Cancel"))
                                .child(Button::new().filled().enabled(enabled).on_press(on_remove).child("Remove")),
                        ),
                )
            })
            .into_element()
    }
}

#[derive(PartialEq)]
struct SessionRow {
    context: ClientContext,
    device_id: String,
    id: String,
    name: String,
    age: Option<String>,
    busy: State<bool>,
    error: State<Option<String>>,
    removal: State<Option<(String, String)>>,
}

impl SessionRow {
    fn format_age(age: Duration) -> String {
        match age.as_secs() {
            0..60 => "just now".to_owned(),
            elapsed @ 60..3600 => format!("{}m ago", elapsed / 60),
            elapsed @ 3600..86_400 => format!("{}h ago", elapsed / 3600),
            elapsed => format!("{}d ago", elapsed / 86_400),
        }
    }
}

impl Component for SessionRow {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.id)
    }

    fn render(&self) -> impl IntoElement {
        let context = self.context;
        let navigation = use_hook(ClientNavigation::get);
        let mut busy = self.busy;
        let mut error = self.error;
        let rename = use_rename({
            let device_id = self.device_id.clone();
            let id = self.id.clone();
            move |name| {
                let device_id = device_id.clone();
                let id = id.clone();
                busy.set(true);
                spawn(async move {
                    error.set(context.rename_session(device_id, &id, &name).await.err());
                    busy.set(false);
                });
            }
        });
        let theme = use_theme();

        let editing = rename.is_editing();
        let enabled = !*busy.read();
        let separator_color = theme.read().color(ColorRole::Border);
        let secondary = theme.read().color(ColorRole::TextSecondary);
        let device_id = self.device_id.clone();
        let id = self.id.clone();

        let menu = {
            let id = self.id.clone();
            let name = self.name.clone();
            let mut removal = self.removal;
            move || {
                let rename_name = name.clone();
                let target = (id.clone(), name.clone());
                let on_remove = move || {
                    removal.set(Some(target.clone()));
                };

                let on_rename = move || {
                    rename.begin(rename_name.clone());
                };

                Menu::new()
                    .child(menu_item(
                        SvgViewer::new(lucide::pencil()),
                        "Rename",
                        on_rename,
                    ))
                    .child(menu_separator(separator_color))
                    .child(menu_item(
                        SvgViewer::new(lucide::trash_2()),
                        "Remove",
                        on_remove,
                    ))
            }
        };
        let touch_menu = menu.clone();
        let on_long_press = move |_| ContextMenu::open(touch_menu());
        let on_secondary_down = move |event: Event<PressEventData>| {
            if enabled && !editing {
                event.stop_propagation();
                ContextMenu::open_from_down(menu());
            }
        };
        let on_open = move |_| {
            if rename.is_editing_untracked() || *busy.peek() {
                return;
            }
            let device_id = device_id.clone();
            let id = id.clone();
            busy.set(true);
            let current = navigation.session_guard();
            spawn(async move {
                error.set(context.open_session(device_id, &id, current).await.err());
                busy.set(false);
            });
        };

        LongPress::new(on_long_press)
            .height(Size::auto())
            .enabled(enabled && !editing)
            .child(
                Button::new()
                    .flat()
                    .expanded()
                    .width(Size::fill())
                    .rounded_lg()
                    .enabled(enabled)
                    .on_secondary_down(on_secondary_down)
                    .on_press(on_open)
                    .child(
                        rect()
                            .a11y_alt(format!("Open session {}", self.id))
                            .width(Size::fill())
                            .horizontal()
                            .content(Content::flex())
                            .cross_align(Alignment::Center)
                            .spacing(8.)
                            .child(
                                SvgViewer::new(lucide::terminal())
                                    .width(Size::px(14.))
                                    .height(Size::px(14.))
                                    .theme_stroke(),
                            )
                            .child(if editing {
                                rename.input().into_element()
                            } else {
                                label()
                                    .width(Size::flex(1.))
                                    .text(self.name.clone())
                                    .body()
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .into_element()
                            })
                            .map(self.age.clone(), |el, age| {
                                el.child(label().text(age).caption().color(secondary))
                            }),
                    ),
            )
    }
}
