use std::time::SystemTime;

use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::router::RouterContext;
use freya_gestures::LongPress;
use freya_page::Page;
use marcterm_ui::remote::ClientContext;

use crate::shell::{action_content, routes::Route, top_bar::TopBar};
use marcterm_ui::WorkspaceRow;

#[derive(Clone, PartialEq)]
enum SessionEdit {
    Rename(String),
    Remove { id: String, name: String },
}

#[derive(PartialEq)]
pub(in crate::shell) struct Sessions;

impl Component for Sessions {
    fn render(&self) -> impl IntoElement {
        let client = use_hook(ClientContext::get);
        let mut busy = use_state(|| false);
        let mut error = use_state(|| None::<String>);
        let mut edit = use_state(|| None::<SessionEdit>);
        let mut name = use_state(String::new);
        let model = client.read();
        let Some(device) = model.current() else {
            return rect().expanded().into_element();
        };
        let enabled = !*busy.read();
        let connected = device.connection.is_some();
        let profile = &device.profile;
        let device_id = profile.id.clone();
        let new_device_id = device_id.clone();
        let reconnect_id = device_id.clone();
        let now = SystemTime::now();

        let page = Page::new(
            rect()
                .width(Size::fill())
                .padding(12.)
                .spacing(8.)
                .maybe(!connected, |el| {
                    let on_press = move |_| {
                        RouterContext::get().push(Route::EditDevice {
                            id: reconnect_id.clone(),
                        });
                    };

                    el.child(device.status.clone())
                        .child(Button::new().on_press(on_press).child("Enter API key"))
                })
                .maybe(connected && device.sessions.is_empty(), |el| {
                    el.child("No sessions yet.")
                })
                .maybe(connected, |el| {
                    el.children(device.sessions.iter().map(|session| {
                        let id = session.id.clone();
                        let edit_id = id.clone();
                        let edit_name = session.name.clone();
                        let device_id = device_id.clone();
                        let menu = move || {
                            let rename_id = edit_id.clone();
                            let rename_name = edit_name.clone();
                            let remove_id = edit_id.clone();
                            let remove_name = edit_name.clone();
                            let on_press = move |_| {
                                edit.set(Some(SessionEdit::Remove {
                                    id: remove_id.clone(),
                                    name: remove_name.clone(),
                                }));
                            };

                            let on_rename = move |_| {
                                name.set(rename_name.clone());
                                edit.set(Some(SessionEdit::Rename(rename_id.clone())));
                            };

                            Menu::new()
                                .child(
                                    MenuItem::new()
                                        .on_press(on_rename)
                                        .child(action_content(lucide::pencil(), "Rename")),
                                )
                                .child(
                                    MenuItem::new()
                                        .on_press(on_press)
                                        .child(action_content(lucide::trash_2(), "Remove")),
                                )
                        };
                        let touch_menu = menu.clone();
                        let on_secondary_down = move |event: Event<PressEventData>| {
                            if enabled {
                                event.stop_propagation();
                                ContextMenu::open_from_down(menu());
                            }
                        };

                        let on_press = move |_| {
                            let device_id = device_id.clone();
                            let id = id.clone();
                            let router = RouterContext::get();
                            if *busy.peek() {
                                return;
                            }
                            busy.set(true);
                            spawn(async move {
                                let current = || router.current::<Route>() == Route::Sessions;
                                let result = client.open_session(device_id, &id, &current).await;
                                if result.is_ok() && current() {
                                    router.push(Route::Session);
                                }
                                error.set(result.err());
                                busy.set(false);
                            });
                        };

                        let on_long_press = move |_| ContextMenu::open(touch_menu());

                        LongPress::new(on_long_press)
                            .key(&session.id)
                            .height(Size::auto())
                            .enabled(enabled)
                            .child(
                                Button::new()
                                    .flat()
                                    .width(Size::fill())
                                    .height(Size::px(48.))
                                    .enabled(enabled)
                                    .on_secondary_down(on_secondary_down)
                                    .on_press(on_press)
                                    .ripple()
                                    .child(
                                        WorkspaceRow::new(
                                            &session.name,
                                            SvgViewer::new(lucide::terminal())
                                                .width(Size::px(18.))
                                                .height(Size::px(18.))
                                                .theme_stroke(),
                                        )
                                        .age(session.age_at(now)),
                                    ),
                            )
                    }))
                })
                .map(error.read().clone(), |el, message| el.child(message)),
        )
        .scroll_body(true)
        .header(
            TopBar::new("Sessions")
                .subtitle(profile.name.clone())
                .maybe(connected, |el| {
                    let on_press = move |_| {
                        let id = new_device_id.clone();
                        let router = RouterContext::get();
                        if *busy.peek() {
                            return;
                        }
                        busy.set(true);
                        spawn(async move {
                            let current = || router.current::<Route>() == Route::Sessions;
                            let result = client.new_session(id, &current).await;
                            if result.is_ok() && current() {
                                router.push(Route::Session);
                                router.push(Route::Terminal);
                            }
                            error.set(result.err());
                            busy.set(false);
                        });
                    };

                    el.action(
                        Button::new()
                            .flat()
                            .enabled(enabled)
                            .on_press(on_press)
                            .ripple()
                            .child(action_content(lucide::plus(), "New session")),
                    )
                }),
        );

        rect().expanded().child(page).map(edit.read().clone(), |el, target| {
            let on_cancel = move |_| edit.set(None);
            let on_close = move |_| {
                if !*busy.peek() { edit.set(None); }
            };
            let (title, content) = match &target {
                SessionEdit::Rename(_) => ("Rename session", Input::new(name).into_element()),
                SessionEdit::Remove { name, .. } => {
                    let message = format!("Remove {name}? This deletes the saved session and stops its terminals. Project files are kept.");
                    ("Remove session?", label().text(message).into_element())
                }
            };
            let on_confirm = move |_| {
                if *busy.peek() { return; }
                let target = target.clone();
                let device_id = device_id.clone();
                let value = name.peek().clone();
                busy.set(true);
                spawn(async move {
                    let result = match target {
                        SessionEdit::Rename(id) => client.rename_session(device_id, &id, &value).await,
                        SessionEdit::Remove { id, .. } => client.remove_session(device_id, &id).await,
                    };
                    error.set(result.err());
                    busy.set(false);
                    edit.set(None);
                });
            };

            let buttons = PopupButtons::new()
                .child(Button::new().enabled(enabled).on_press(on_cancel).child("Cancel"))
                .child(Button::new().filled().enabled(enabled).on_press(on_confirm).child("Confirm"));
            el.child(Popup::new().width(Size::window_percent(90.)).on_close_request(on_close)
                .child(PopupTitle::new(title.to_owned())).child(PopupContent::new().child(content)).child(buttons))
        }).into_element()
    }
}
