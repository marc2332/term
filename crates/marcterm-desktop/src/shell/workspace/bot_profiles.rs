use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use freya::prelude::*;
use marcterm_protocol::{
    AgentActivity, AgentCatalog, AgentIcon, AgentProfileDefinition, AgentProfileDraft,
    AgentProfileSummary, AgentTarget, LaunchAgentRequest, UpdateAgentProfile,
};
use marcterm_ui::BotIcon;
use marcterm_ui::remote::ClientContext;
use marcterm_ui::state::{AppRadio, AppState, TabId};
use marcterm_ui::workspace::WorkspaceBackend;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct BotUi {
    pub catalog: State<Option<Result<AgentCatalog, String>>>,
    pub expanded: State<bool>,
    pub runs: State<HashMap<TabId, BotRun>>,
    pub acknowledged_stops: State<HashSet<TabId>>,
    backend: State<Option<Rc<WorkspaceBackend>>>,
    generation: State<u64>,
    editor: State<Option<EditorRequest>>,
}

#[derive(Clone, PartialEq)]
pub(super) enum BotRun {
    Pending(TabId),
    Unknown(TabId),
    Failed(String),
}

impl BotRun {
    pub fn panel(&self) -> Option<TabId> {
        match self {
            Self::Pending(panel) | Self::Unknown(panel) => Some(*panel),
            Self::Failed(_) => None,
        }
    }

    pub fn status_message(&self) -> Option<&str> {
        match self {
            Self::Pending(_) => None,
            Self::Unknown(_) => Some("Launch outcome unknown"),
            Self::Failed(error) => Some(error),
        }
    }
}

#[derive(Clone, PartialEq)]
struct EditorRequest {
    key: TabId,
    definition: Option<AgentProfileDefinition>,
    remove: bool,
}

impl BotUi {
    pub fn use_provider() -> Self {
        let ui = Self {
            catalog: use_state(|| None),
            expanded: use_state(|| true),
            runs: use_state(HashMap::new),
            acknowledged_stops: use_state(HashSet::new),
            backend: use_state(|| None),
            generation: use_state(|| 0),
            editor: use_state(|| None),
        };
        use_provide_context(move || ui);
        ui
    }

    pub fn get() -> Self {
        consume_context()
    }

    pub fn sync(mut self, backend: Option<Rc<WorkspaceBackend>>) {
        if *self.backend.peek() == backend {
            return;
        }
        self.backend.set(backend);
        self.catalog.set(None);
        self.editor.set(None);
        self.runs.write().clear();
        self.acknowledged_stops.write().clear();
        self.refresh();
    }

    pub fn acknowledge_stopped(mut self, state: &AppState) {
        let mut notifications = HashSet::new();
        for tab in &state.tabs {
            tab.panels.visit_leaves(&mut |leaf, _, _| {
                if let Some(AgentActivity::Stopped(id)) =
                    leaf.agent().and_then(|agent| agent.activity)
                {
                    notifications.insert(id);
                }
            });
        }
        self.acknowledged_stops.set_if_modified(notifications);
    }

    pub fn refresh(mut self) {
        let generation = self.generation.peek().wrapping_add(1);
        self.generation.set(generation);
        let Some(backend) = self.backend.peek().clone() else {
            return;
        };
        spawn_in_window(async move {
            let result = backend
                .connection
                .agent_catalog()
                .await
                .map_err(String::from);
            if *self.generation.peek() == generation {
                self.catalog.set_if_modified(Some(result));
            }
        });
    }

    pub fn add(mut self) {
        self.editor.set(Some(EditorRequest {
            key: TabId::new(),
            definition: None,
            remove: false,
        }));
    }

    pub fn edit(mut self, mut radio: AppRadio, profile: TabId, remove: bool) {
        let Some(backend) = self.backend.peek().clone() else {
            return;
        };
        spawn_in_window(async move {
            let result = backend.connection.agent_profile(profile).await;
            if self.backend.peek().as_ref() != Some(&backend) {
                return;
            }
            match result {
                Ok(definition) => self.editor.set(Some(EditorRequest {
                    key: TabId::new(),
                    definition: Some(definition),
                    remove,
                })),
                Err(error) => radio.write().notice = Some(error.to_string()),
            }
        });
    }

    pub fn start(mut self, profile: TabId) {
        if self
            .runs
            .peek()
            .get(&profile)
            .is_some_and(|run| run.panel().is_some())
        {
            return;
        }
        let Some(backend) = self.backend.peek().clone() else {
            return;
        };
        let panel_id = TabId::new();
        self.runs.write().insert(profile, BotRun::Pending(panel_id));
        spawn_in_window(async move {
            let result = backend
                .launch_agent(&LaunchAgentRequest {
                    target: AgentTarget::Standalone,
                    panel_id,
                    profile_id: profile,
                })
                .await;
            if self.backend.peek().as_ref() != Some(&backend)
                || self.runs.peek().get(&profile).and_then(BotRun::panel) != Some(panel_id)
            {
                return;
            }
            let state = match result {
                Ok(()) => return,
                Err(error) if error.is_ambiguous_agent_launch() => BotRun::Unknown(panel_id),
                Err(error) => BotRun::Failed(error.to_string()),
            };
            self.runs.write().insert(profile, state);
        });
    }

    pub fn reconcile(mut self, mut radio: AppRadio) {
        let state = radio.read();
        let runs = self.runs.read();
        let completed: Vec<_> = runs
            .iter()
            .filter_map(|(profile, run)| {
                let panel = run.panel()?;
                state.tab(panel).map(|_| (*profile, panel))
            })
            .collect();
        drop(runs);
        drop(state);
        if completed.is_empty() {
            return;
        }
        for (profile, panel) in completed {
            self.runs.write().remove(&profile);
            radio.write().switch_to_tab(panel);
        }
    }

    pub const ICON_SIZE: f32 = 15.;

    pub fn icon(icon: AgentIcon) -> SvgViewer {
        BotIcon(icon)
            .svg()
            .width(Size::px(Self::ICON_SIZE))
            .height(Size::px(Self::ICON_SIZE))
    }

    pub fn profile_label(profile: &AgentProfileSummary) -> Rect {
        rect()
            .width(Size::fill())
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(6.)
            .map(profile.icon, |row, icon| row.child(Self::icon(icon)))
            .child(label().text(profile.name.clone()).max_lines(1))
    }
}

#[derive(PartialEq)]
pub(super) struct BotEditorHost;

impl Component for BotEditorHost {
    fn render(&self) -> impl IntoElement {
        let ui = use_hook(BotUi::get);
        let request = ui.editor.read().clone();
        rect().maybe_child(request.map(|request| BotEditor { request }))
    }
}

#[derive(PartialEq)]
struct BotEditor {
    request: EditorRequest,
}

impl Component for BotEditor {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.request.key)
    }

    fn render(&self) -> impl IntoElement {
        let mut ui = use_hook(BotUi::get);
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
        let mut pending = use_state(|| false);
        let mut error = use_state(|| None::<String>);
        let context = use_hook(ClientContext::get);

        let key = self.request.key;
        let identity = initial.map(|profile| (profile.id, profile.revision));
        let remove = self.request.remove;
        let mut close = move || {
            if !*pending.peek() {
                ui.editor.set(None);
            }
        };
        let on_close_request = move |_| close();
        let on_cancel = move |_| close();
        let on_save = move |_| {
            if *pending.peek() {
                return;
            }
            let Some(backend) = ui.backend.peek().clone() else {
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
            let draft = AgentProfileDraft {
                name: name.peek().clone(),
                executable,
                icon: *icon.peek(),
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
                if ui
                    .editor
                    .peek()
                    .as_ref()
                    .is_none_or(|editor| editor.key != key)
                    || ui.backend.peek().as_ref() != Some(&backend)
                {
                    return;
                }
                match result {
                    Ok(()) => {
                        ui.editor.set(None);
                        ui.refresh();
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
                                                        button = button.background((60, 75, 96));
                                                    }
                                                    button.child(match choice {
                                                        Some(choice) => {
                                                            BotUi::icon(choice).into_element()
                                                        }
                                                        None => label().text("None").into_element(),
                                                    })
                                                }),
                                        ),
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
