use freya::prelude::*;
use freya::radio::{use_radio, use_radio_station};
use marcterm_protocol::{
    AgentIcon, AgentIconColor, AgentProfileDraft, AgentProfileSummary, UpdateAgentProfile,
};
use marcterm_ui::BotIcon;
use marcterm_ui::remote::ClientContext;
use marcterm_ui::state::{AppChannel, AppStation, BotEditorRequest, BotState, TabId};

pub(super) const PROFILE_ICON_SIZE: f32 = 15.;

pub(super) fn profile_icon(icon: BotIcon) -> SvgViewer {
    icon.svg()
        .width(Size::px(PROFILE_ICON_SIZE))
        .height(Size::px(PROFILE_ICON_SIZE))
}

pub(super) fn profile_label(profile: &AgentProfileSummary) -> Rect {
    rect()
        .width(Size::fill())
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(6.)
        .maybe_child(BotIcon::for_profile(profile).map(profile_icon))
        .child(label().text(profile.name.clone()).max_lines(1))
}

#[derive(PartialEq)]
pub(super) struct BotEditorHost;

impl BotEditorHost {
    pub fn add(mut station: AppStation) {
        station.write_channel(AppChannel::Bots).bots.editor = Some(BotEditorRequest {
            key: TabId::new(),
            definition: None,
            remove: false,
        });
    }

    pub fn edit(mut station: AppStation, profile: TabId, remove: bool) {
        let Some(backend) = station.peek().backend.clone() else {
            return;
        };
        spawn_in_window(async move {
            let result = backend.connection.agent_profile(profile).await;
            if station.peek().backend.is_none() {
                return;
            }
            match result {
                Ok(definition) => {
                    station.write_channel(AppChannel::Bots).bots.editor = Some(BotEditorRequest {
                        key: TabId::new(),
                        definition: Some(definition),
                        remove,
                    });
                }
                Err(error) => {
                    station.write_channel(AppChannel::Tabs).notice = Some(error.to_string())
                }
            }
        });
    }
}

impl Component for BotEditorHost {
    fn render(&self) -> impl IntoElement {
        let bots = use_radio(AppChannel::Bots);
        let request = bots.read().bots.editor.clone();
        rect().maybe_child(request.map(|request| BotEditor { request }))
    }
}

#[derive(PartialEq)]
struct BotEditor {
    request: BotEditorRequest,
}

impl BotEditor {
    fn icon_colors(
        mut color: State<Option<AgentIconColor>>,
        selected: Option<AgentIconColor>,
        active: Color,
    ) -> Rect {
        rect()
            .width(Size::fill())
            .horizontal()
            .spacing(4.)
            .content(Content::wrap_spacing(4.))
            .child(
                Button::new()
                    .flat()
                    .maybe(selected.is_none(), |button| button.background(active))
                    .on_press(move |_| color.set(None))
                    .child("Default"),
            )
            .children(BotIcon::COLORS.into_iter().map(move |(choice, name)| {
                Button::new()
                    .flat()
                    .maybe(selected == Some(choice), |button| button.background(active))
                    .on_press(move |_| color.set(Some(choice)))
                    .child(
                        rect()
                            .width(Size::px(15.))
                            .height(Size::px(15.))
                            .corner_radius(8.)
                            .background(BotIcon::stroke(choice))
                            .a11y_alt(format!("{name} icon color")),
                    )
            }))
    }
}

impl Component for BotEditor {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.request.key)
    }

    fn render(&self) -> impl IntoElement {
        let mut bots = use_radio(AppChannel::Bots);
        let mut station: AppStation = use_radio_station();
        let initial = self.request.definition.as_ref();
        let name = use_state(|| {
            initial
                .map(|profile| profile.draft.name.clone())
                .unwrap_or_default()
        });
        let command = use_state(|| {
            initial.map_or_else(String::new, |profile| {
                shell_words::join(
                    std::iter::once(&profile.draft.executable).chain(&profile.draft.args),
                )
            })
        });
        let icon =
            use_state(|| initial.map_or(Some(AgentIcon::Robot), |profile| profile.draft.icon));
        let icon_color = use_state(|| initial.and_then(|profile| profile.draft.icon_color));
        let theme = use_theme();
        let mut pending = use_state(|| false);
        let mut error = use_state(|| None::<String>);
        let context = use_hook(ClientContext::get);

        let key = self.request.key;
        let identity = initial.map(|profile| (profile.id, profile.revision));
        let remove = self.request.remove;
        let mut close = move || {
            if !*pending.peek() {
                bots.write().bots.editor = None;
            }
        };
        let on_close_request = move |_| close();
        let on_cancel = move |_| close();
        let on_save = move |_| {
            if *pending.peek() {
                return;
            }
            let Some(backend) = station.peek().backend.clone() else {
                return;
            };
            let mut words = match shell_words::split(&command.peek()) {
                Ok(words) => words.into_iter(),
                Err(_) => {
                    error.set(Some("Close the unmatched quote in the command.".into()));
                    return;
                }
            };
            let Some(executable) = words.next().filter(|word| !word.is_empty()) else {
                error.set(Some(
                    "Enter a command that starts with an executable.".into(),
                ));
                return;
            };
            let selected_icon = *icon.peek();
            let draft = AgentProfileDraft {
                name: name.peek().clone(),
                executable,
                icon: selected_icon,
                icon_color: icon_color
                    .peek()
                    .filter(|_| selected_icon.is_some_and(AgentIcon::supports_color)),
                args: words.collect(),
            };

            pending.set(true);
            error.set(None);
            spawn_in_window(async move {
                let result = match identity {
                    Some((id, revision)) if remove => {
                        backend.connection.remove_agent_profile(id, revision).await
                    }
                    Some((id, revision)) => backend
                        .connection
                        .update_agent_profile(id, &UpdateAgentProfile { revision, draft })
                        .await
                        .map(drop),
                    None => backend
                        .connection
                        .create_agent_profile(&draft)
                        .await
                        .map(drop),
                };
                if station
                    .peek()
                    .bots
                    .editor
                    .as_ref()
                    .is_none_or(|editor| editor.key != key)
                {
                    return;
                }
                match result {
                    Ok(()) => {
                        station.write_channel(AppChannel::Bots).bots.editor = None;
                        BotState::refresh_catalog(station);
                    }
                    Err(failure) => {
                        error.set(Some(failure.to_string()));
                        pending.set(false);
                    }
                }
            });
        };

        let host = context
            .read()
            .current()
            .map(|device| device.profile.name.clone())
            .unwrap_or_default();
        let title = if remove {
            "Remove bot"
        } else if initial.is_some() {
            "Edit bot"
        } else {
            "Add bot"
        };
        let selected_icon = *icon.read();
        let selected_color = *icon_color.read();
        let active = theme.read().color(ColorRole::Active);
        Popup::new()
            .on_close_request(on_close_request)
            .child(PopupTitle::new(format!("{title} · {host}")))
            .child(
                PopupContent::new().child(
                    rect()
                        .width(Size::fill())
                        .vertical()
                        .spacing(8.)
                        .maybe(remove, |content| content.child("Running panels stay open."))
                        .maybe(!remove, |content| {
                            content
                                .child("Name")
                                .child(
                                    Input::new(name)
                                        .width(Size::fill())
                                        .placeholder("Bot name")
                                        .auto_focus(true),
                                )
                                .child("Icon")
                                .child(
                                    rect()
                                        .width(Size::fill())
                                        .horizontal()
                                        .spacing(4.)
                                        .content(Content::wrap_spacing(4.))
                                        .children(
                                            std::iter::once(None)
                                                .chain(AgentIcon::ALL.into_iter().map(Some))
                                                .map(|choice| {
                                                    let mut icon = icon;
                                                    let mut button = Button::new()
                                                        .flat()
                                                        .on_press(move |_| icon.set(choice));
                                                    if selected_icon == choice {
                                                        button = button.background(active);
                                                    }
                                                    button.child(match choice {
                                                        Some(choice) => {
                                                            let preview_color = selected_color
                                                                .filter(|_| {
                                                                    selected_icon == Some(choice)
                                                                });
                                                            profile_icon(BotIcon::new(
                                                                choice,
                                                                preview_color,
                                                            ))
                                                            .into_element()
                                                        }
                                                        None => label().text("None").into_element(),
                                                    })
                                                }),
                                        ),
                                )
                                .maybe(
                                    selected_icon.is_some_and(AgentIcon::supports_color),
                                    |content| {
                                        content.child("Icon color").child(Self::icon_colors(
                                            icon_color,
                                            selected_color,
                                            active,
                                        ))
                                    },
                                )
                                .child("Command")
                                .child(
                                    Input::new(command)
                                        .width(Size::fill())
                                        .height(Size::px(112.))
                                        .multiline(true)
                                        .placeholder("Executable and arguments"),
                                )
                        })
                        .maybe_child(
                            error
                                .read()
                                .clone()
                                .map(|message| label().text(message).color((235, 155, 155))),
                        ),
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
                            .on_press(on_save)
                            .child(if *pending.read() {
                                "Working…"
                            } else if remove {
                                "Remove"
                            } else {
                                "Save"
                            }),
                    ),
            )
    }
}
