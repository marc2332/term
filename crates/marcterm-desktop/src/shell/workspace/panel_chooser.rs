use std::path::PathBuf;
use std::rc::Rc;

use freya::prelude::*;
use freya::radio::*;
use marcterm_protocol::{AgentTarget, LaunchAgentRequest};
use marcterm_ui::state::{
    AppAction, AppChannel, AppRadio, AppState, AppStation, Axis, BotState, TabId,
};
use marcterm_ui::workspace::WorkspaceBackend;

use crate::shell::workspace::bot_profiles::{BotEditorHost, profile_label};
use crate::shell::workspace::tab_content::ExpandedPanel;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct SplitChooser(pub State<Option<SplitRequest>>);

#[derive(Clone, PartialEq)]
pub(super) struct SplitRequest {
    pub tab: TabId,
    pub source: AccessibilityId,
    pub axis: Axis,
    focus: AccessibilityId,
    backend: Rc<WorkspaceBackend>,
    project: PathBuf,
    worktree: PathBuf,
    status: Option<SplitStatus>,
}

#[derive(Clone, PartialEq)]
enum SplitStatus {
    Starting(TabId),
    Opening(TabId),
    Unknown(TabId),
    Failed(String),
}

impl SplitStatus {
    fn panel_id(&self) -> Option<TabId> {
        match self {
            Self::Starting(id) | Self::Opening(id) | Self::Unknown(id) => Some(*id),
            Self::Failed(_) => None,
        }
    }
}

impl SplitChooser {
    pub fn get() -> Self {
        consume_context()
    }

    pub fn split(
        mut self,
        mut radio: AppRadio,
        station: AppStation,
        tab_id: TabId,
        source: AccessibilityId,
        axis: Axis,
    ) {
        let state = station.peek();
        let Some(tab) = state.tab(tab_id) else { return };
        if !tab.panels.contains(source) || (tab.worktree.is_none() && tab.panels.agent().is_some())
        {
            return;
        }
        let mut expansion = ExpandedPanel::get();
        if let Some(expansion) = &mut expansion {
            expansion.0.set_if_modified(None);
        }
        if tab.worktree.is_none() {
            drop(state);
            if let Some(tab) = radio.write().tab_mut(tab_id) {
                tab.activate_panel(source);
            }
            AppAction::SplitPanel(axis).dispatch(radio);
            return;
        }
        if let Some(request) = self.0.peek().as_ref() {
            if request.tab == tab_id && request.source == source && request.axis == axis {
                request.focus.request_focus();
                return;
            }
            if request
                .status
                .as_ref()
                .and_then(SplitStatus::panel_id)
                .is_some()
            {
                drop(state);
                radio.write().notice = Some(
                    "A bot split is still pending. Finish or hide it before splitting again."
                        .into(),
                );
                return;
            }
        }
        let (Some(backend), Some(worktree), Some(project)) = (
            state.backend.clone(),
            tab.worktree.clone(),
            tab.project.and_then(|id| state.project(id)),
        ) else {
            return;
        };
        self.0.set(Some(SplitRequest {
            tab: tab_id,
            source,
            axis,
            focus: AccessibilityId::new_unique(),
            backend,
            worktree,
            project: project.root.clone(),
            status: None,
        }));
    }

    pub fn reconcile(mut self, mut radio: AppRadio) {
        let request = self.0.read().clone();
        let Some(request) = request else { return };
        let state = radio.read();
        if state.backend.as_ref() != Some(&request.backend) {
            drop(state);
            self.0.set(None);
            return;
        }
        let tab = state.tab(request.tab);
        let panel = request
            .status
            .as_ref()
            .and_then(SplitStatus::panel_id)
            .and_then(|id| tab.and_then(|tab| tab.panels.agent_panel(id)));
        let valid_source = tab.is_some_and(|tab| tab.panels.contains(request.source));
        let active = state.active_tab().is_some_and(|tab| tab.id == request.tab);
        drop(state);
        if let Some(panel) = panel {
            self.0.set(None);
            if active && let Some(tab) = radio.write().tab_mut(request.tab) {
                tab.activate_panel(panel);
                panel.request_focus();
            }
        } else if !valid_source {
            self.0.set(None);
            if request
                .status
                .as_ref()
                .and_then(SplitStatus::panel_id)
                .is_some()
            {
                radio.write().notice = Some("The source panel closed during launch. Check the synced layout before trying again.".into());
            }
        }
    }

    fn choose(mut self, station: AppStation, choice: Choice) {
        let Some(mut request) = self.0.peek().clone() else {
            return;
        };
        if request
            .status
            .as_ref()
            .and_then(SplitStatus::panel_id)
            .is_some()
        {
            return;
        }
        let state = station.peek();
        if state.backend.as_ref() != Some(&request.backend) {
            return;
        }
        let source = state
            .tab(request.tab)
            .and_then(|tab| tab.panels.handle(request.source));
        let Some(session_id) = source.and_then(|handle| request.backend.session_id(handle.id()))
        else {
            drop(state);
            request.status = Some(SplitStatus::Failed("Source terminal is not ready".into()));
            self.0.set(Some(request));
            return;
        };
        drop(state);
        match choice {
            Choice::Terminal => {
                match AppState::split_worktree_shell(
                    station,
                    request.tab,
                    request.source,
                    request.axis,
                ) {
                    Ok(panel) => {
                        self.0.set(None);
                        panel.request_focus();
                    }
                    Err(error) => {
                        request.status = Some(SplitStatus::Failed(error.to_string()));
                        self.0.set(Some(request));
                    }
                }
            }
            Choice::Profile(profile_id) => {
                let panel_id = TabId::new();
                request.status = Some(SplitStatus::Starting(panel_id));
                self.0.set(Some(request.clone()));
                spawn_in_window(async move {
                    let result = request
                        .backend
                        .launch_agent(&LaunchAgentRequest {
                            target: AgentTarget::WorktreeSplit {
                                project: request.project.clone(),
                                worktree: request.worktree.clone(),
                                target_session_id: session_id,
                                vertical: request.axis == Axis::Vertical,
                            },
                            panel_id,
                            profile_id,
                        })
                        .await;
                    if self
                        .0
                        .peek()
                        .as_ref()
                        .and_then(|pending| pending.status.as_ref())
                        .and_then(SplitStatus::panel_id)
                        != Some(panel_id)
                    {
                        return;
                    }
                    request.status = Some(match result {
                        Ok(()) => SplitStatus::Opening(panel_id),
                        Err(error) if error.is_ambiguous_agent_launch() => {
                            SplitStatus::Unknown(panel_id)
                        }
                        Err(error) => SplitStatus::Failed(error.to_string()),
                    });
                    self.0.set(Some(request));
                });
            }
            _ => {}
        }
    }

    fn dismiss(mut self) {
        let source = self.0.peek().as_ref().map(|request| request.source);
        self.0.set(None);
        if let Some(source) = source {
            source.request_focus();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Terminal,
    Catalog,
    Back,
    Add,
    Profile(TabId),
}

#[derive(PartialEq)]
pub(super) struct PanelChooser {
    pub request: SplitRequest,
}

impl Component for PanelChooser {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.request.focus.0)
    }

    fn render(&self) -> impl IntoElement {
        let chooser = use_hook(SplitChooser::get);
        let bots = use_radio(AppChannel::Bots);
        let station = use_radio_station();
        let mut catalog_open = use_state(|| false);
        let mut focused = use_state(|| Choice::Terminal);
        let focus_id = self.request.focus;
        let focus = use_focus(focus_id);
        let theme = use_theme();
        let mut scroll = use_scroll_controller(ScrollConfig::default);
        use_side_effect(move || focus_id.request_focus());

        let state = bots.read();
        let catalog = &state.bots.catalog;
        let profiles = catalog.as_ref().and_then(|result| result.as_ref().ok());
        let in_catalog = *catalog_open.read();
        let mut choices = Vec::new();
        if in_catalog {
            if let Some(profiles) = profiles {
                choices.extend(
                    profiles
                        .profiles
                        .iter()
                        .map(|profile| Choice::Profile(profile.id)),
                );
                if profiles.profiles.is_empty() {
                    choices.push(Choice::Add);
                }
            }
            choices.push(Choice::Back);
        } else {
            choices.extend([Choice::Terminal, Choice::Catalog]);
        }
        let selected = if choices.contains(&focused()) {
            focused()
        } else {
            choices[0]
        };
        let submitted = self
            .request
            .status
            .as_ref()
            .and_then(SplitStatus::panel_id)
            .is_some();
        let unknown = matches!(self.request.status, Some(SplitStatus::Unknown(_)));
        let on_select = move |choice| match choice {
            Choice::Catalog => {
                catalog_open.set(true);
                focused.set(Choice::Catalog);
                scroll.scroll_to(ScrollPosition::Start, Direction::Vertical);
                BotState::refresh_catalog(station);
            }
            Choice::Back => {
                catalog_open.set(false);
                focused.set(Choice::Catalog);
                scroll.scroll_to(ScrollPosition::Start, Direction::Vertical);
            }
            Choice::Add => BotEditorHost::add(station),
            _ => chooser.choose(station, choice),
        };
        let on_key_down = {
            let mut on_select = on_select;
            let choices = choices.clone();
            move |event: Event<KeyboardEventData>| {
                event.stop_propagation();
                let Key::Named(key) = event.key else { return };
                if submitted {
                    return;
                }
                let index = choices
                    .iter()
                    .position(|choice| *choice == selected)
                    .unwrap_or(0);
                match key {
                    NamedKey::ArrowUp | NamedKey::ArrowDown => {
                        let next = if key == NamedKey::ArrowUp {
                            index.saturating_sub(1)
                        } else {
                            (index + 1).min(choices.len() - 1)
                        };
                        focused.set(choices[next]);
                        let top = next as f64 * 34.;
                        let current = scroll.position().peek().y;
                        let viewport = if in_catalog { 180. } else { 80. };
                        if top < current {
                            scroll.scroll_to_y(top);
                        } else if top + 34. > current + viewport {
                            scroll.scroll_to_y(top + 34. - viewport);
                        }
                    }
                    NamedKey::Enter => on_select(selected),
                    NamedKey::Escape if in_catalog => on_select(Choice::Back),
                    NamedKey::Escape => chooser.dismiss(),
                    _ => return,
                }
                event.prevent_default();
            }
        };
        let error = match &self.request.status {
            Some(SplitStatus::Failed(error)) => Some(error.as_str()),
            _ if in_catalog => catalog
                .as_ref()
                .and_then(|result| result.as_ref().err())
                .map(String::as_str),
            _ => None,
        };

        let selected_background = theme.read().color(ColorRole::Active);
        let title = match self.request.axis {
            Axis::Horizontal => "Split Right chooser",
            Axis::Vertical => "Split Down chooser",
        };
        rect().expanded().center().a11y_id(focus_id).a11y_focusable(true).a11y_alt(title)
            .on_key_down(on_key_down)
            .child(rect().width(Size::fill()).height(Size::fill()).center().vertical().spacing(6.)
                .maybe(submitted, |content| content.child(if unknown { "Launch outcome unknown. Check the synced layout before trying again." } else { "Opening bot…" })
                    .maybe(unknown, |content| content.child(Button::new().on_press(move |_| chooser.dismiss()).child("Hide"))))
                .maybe(!submitted, |content| content
                    .maybe_child(error.map(|error| label().text(error.to_owned()).color((235, 155, 155))))
                    .maybe(in_catalog && profiles.is_some_and(|catalog| catalog.profiles.is_empty()), |content| content.child(label().text("No bots configured on this host")))
                    .maybe(in_catalog && catalog.is_none(), |content| content.child("Loading bots…"))
                    .child(ScrollView::new_controlled(scroll).width(Size::fill()).height(Size::px(if in_catalog { 180. } else { 80. }))
                        .child(rect().width(Size::fill()).vertical().cross_align(Alignment::Center).children(choices.into_iter().map(|choice| {
                            let mut on_select = on_select;
                            let mut button = Button::new().flat().width(Size::px(174.)).height(Size::px(34.))
                                .focusable(false).on_press(move |_| on_select(choice));
                            if focus().is_focused() && selected == choice { button = button.background(selected_background); }
                            match choice {
                                Choice::Terminal => button.child(label().text("Terminal")),
                                Choice::Catalog => button.child(label().text("Choose a bot…")),
                                Choice::Back => button.child("Back"),
                                Choice::Add => button.child("Add a bot…"),
                                Choice::Profile(id) => button.maybe_child(profiles.and_then(|catalog| catalog.profiles.iter().find(|profile| profile.id == id)).map(profile_label)),
                            }
                        }))))
                )
            )
    }
}
