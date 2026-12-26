use std::collections::{HashMap, HashSet};

use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;
use freya::router::RouterContext;
use marcterm_protocol::{AgentActivity, AgentIcon, AgentProfileSummary};
use marcterm_ui::state::{
    AppAction, AppChannel, AppState, AppStation, BotRun, BotState, Tab, TabId,
};
use marcterm_ui::{BotIcon, TerminalProgress, WorkspaceRow};
use rio_vt::event::ProgressReport;

use crate::shell::chrome::menu::{menu_item, menu_separator};
use crate::shell::routes::Route;
use crate::shell::workspace::bot_profiles::{BotEditorHost, PROFILE_ICON_SIZE, profile_icon};
use crate::shell::workspace::tab_bar::SidebarItem;
use crate::shell::workspace::tab_bar::heading::{
    SECTION_HEIGHT, hover_action_slot, section_button, section_heading,
};
use crate::shell::workspace::tab_bar::menus::{show_sidebar_menu, with_sidebar_menu};
use crate::shell::workspace::tab_bar::worktree_item::WorktreeItem;

const NESTED_INDENT: f32 = 12.;
const BRANCH_GUTTER: f32 = 10.;
const RUN_TITLE_GUTTER: f32 = 24.;
const PANEL_ICON_GAP: f32 = 6.;

#[derive(Clone, PartialEq)]
pub(super) enum BotRow {
    Header {
        expanded: bool,
        compact: bool,
    },
    Profile {
        profile: AgentProfileSummary,
        available: bool,
        busy: bool,
    },
    Status {
        profile: Option<TabId>,
        message: String,
        unknown: bool,
    },
    Panel {
        tab: TabId,
        panel: AccessibilityId,
        panel_id: TabId,
        parent_index: usize,
        panel_index: usize,
        title: String,
        profile_id: TabId,
        saved_icon: Option<BotIcon>,
        progress: Option<ProgressReport>,
        activity: Option<AgentActivity>,
        active: bool,
        standalone: bool,
        indent: f32,
    },
}

impl BotRow {
    pub fn append_catalog(items: &mut Vec<SidebarItem>, state: &AppState, compact: bool) {
        let expanded = state.bots.expanded;
        items.push(SidebarItem::Bot(Self::Header { expanded, compact }));
        if !expanded || compact {
            return;
        }
        let catalog = &state.bots.catalog;
        let mut groups = Vec::new();
        match catalog.as_ref() {
            Some(Ok(catalog)) => {
                groups.extend(
                    catalog
                        .profiles
                        .iter()
                        .cloned()
                        .map(|profile| (profile, true)),
                );
            }
            Some(Err(message)) => {
                items.push(SidebarItem::Bot(Self::Status {
                    profile: None,
                    message: message.clone(),
                    unknown: false,
                }));
            }
            None => {}
        }
        let mut known: HashSet<_> = groups.iter().map(|(profile, _)| profile.id).collect();
        let mut children: HashMap<_, Vec<_>> = HashMap::new();
        for tab in state.tabs.iter().filter(|tab| tab.project.is_none()) {
            let Some(agent) = tab.panels.agent() else {
                continue;
            };
            if known.insert(agent.profile.id) {
                groups.push((agent.profile.clone(), false));
            }
            children
                .entry(agent.profile.id)
                .or_default()
                .push((tab, agent));
        }
        let runs = &state.bots.runs;
        let active_tab = state.active_tab().map(|tab| tab.id);
        for (parent_index, (profile, available)) in groups.into_iter().enumerate() {
            let profile_id = profile.id;
            let run = runs.get(&profile_id);
            items.push(SidebarItem::Bot(Self::Profile {
                profile,
                available,
                busy: run.is_some_and(|run| run.panel().is_some()),
            }));
            if let Some(run) = run
                && let Some(message) = run.status_message()
            {
                items.push(SidebarItem::Bot(Self::Status {
                    profile: Some(profile_id),
                    message: message.to_owned(),
                    unknown: matches!(run, BotRun::Unknown(_)),
                }));
            }
            for (panel_index, (tab, agent)) in children
                .remove(&profile_id)
                .unwrap_or_default()
                .into_iter()
                .enumerate()
            {
                items.push(SidebarItem::Bot(Self::Panel {
                    tab: tab.id,
                    panel: tab.active_panel,
                    panel_id: agent.panel_id,
                    parent_index,
                    panel_index,
                    title: agent.display_title().to_owned(),
                    profile_id: agent.profile.id,
                    saved_icon: BotIcon::for_profile(&agent.profile),
                    progress: tab.panel_progress(tab.active_panel),
                    activity: agent.activity,
                    active: active_tab == Some(tab.id),
                    standalone: true,
                    indent: NESTED_INDENT * 2.,
                }));
            }
        }
    }

    pub fn append_worktree(
        items: &mut Vec<SidebarItem>,
        tab: &Tab,
        parent_index: usize,
        active: bool,
        grouped: bool,
    ) {
        let mut panel_index = 0;
        tab.panels.visit_leaves(&mut |leaf, panel, _| {
            let Some(agent) = leaf.agent() else { return };
            items.push(SidebarItem::Bot(Self::Panel {
                tab: tab.id,
                panel,
                panel_id: agent.panel_id,
                parent_index,
                panel_index,
                title: agent.display_title().to_owned(),
                profile_id: agent.profile.id,
                saved_icon: BotIcon::for_profile(&agent.profile),
                progress: tab.panel_progress(panel),
                activity: agent.activity,
                active: active && tab.active_panel == panel,
                standalone: false,
                indent: if grouped {
                    NESTED_INDENT * 2.
                } else {
                    NESTED_INDENT
                },
            }));
            panel_index += 1;
        });
    }

    fn branch_guide(indent: f32, height: f32, color: Color) -> Rect {
        rect()
            .width(Size::px(indent + BRANCH_GUTTER))
            .height(Size::px(height))
            .interactive(false)
            .child(
                rect()
                    .position(
                        Position::new_absolute()
                            .left(indent + 3.)
                            .top(-SidebarItem::GAP),
                    )
                    .width(Size::px(BRANCH_GUTTER - 3.))
                    .height(Size::px(height / 2. + SidebarItem::GAP))
                    .child(
                        rect()
                            .width(Size::px(1.))
                            .height(Size::fill())
                            .background(color),
                    )
                    .child(
                        rect()
                            .position(Position::new_absolute().bottom(0.))
                            .width(Size::fill())
                            .height(Size::px(1.))
                            .background(color),
                    ),
            )
    }

    pub fn height(&self, scale: f32) -> f32 {
        match self {
            Self::Header { .. } => SECTION_HEIGHT,
            Self::Status { .. } => 34. * scale.max(1.),
            _ => 28. * scale.max(1.),
        }
    }
}

impl Component for BotRow {
    fn render_key(&self) -> DiffKey {
        match self {
            Self::Header { .. } => DiffKey::from(&"bots"),
            Self::Profile { profile, .. } => DiffKey::from(&("bot-profile", profile.id)),
            Self::Status { profile, .. } => DiffKey::from(&("bot-status", profile)),
            Self::Panel { panel_id, .. } => DiffKey::from(panel_id),
        }
    }

    fn render(&self) -> impl IntoElement {
        let mut bots = use_radio(AppChannel::Bots);
        let station: AppStation = use_radio_station();
        let mut radio = use_radio(AppChannel::Tabs);
        let router = use_hook(RouterContext::get);
        let theme = use_theme();
        let mut hover = use_state(|| false);
        let hovered = *hover.read();
        let on_enter = move |_| hover.set_if_modified(true);
        let on_leave = move |_| hover.set_if_modified(false);
        let scale = *theme.read().get_var::<f32>(TextRole::Control.key()) / 14.;
        let height = self.height(scale);

        let content = match self.clone() {
            Self::Header { expanded, compact } => section_button()
                .on_press(move |_| {
                    let expanded = !station.peek().bots.expanded;
                    bots.write().bots.expanded = expanded;
                    if expanded {
                        BotState::refresh_catalog(station);
                    }
                })
                .child(
                    section_heading(
                        "Bots".into(),
                        !expanded,
                        compact,
                        Some(
                            profile_icon(BotIcon::new(AgentIcon::Robot, None))
                                .width(Size::px(14.))
                                .height(Size::px(14.))
                                .stroke((150, 150, 150)),
                        ),
                    )
                    .height(Size::fill())
                    .a11y_alt("Toggle bots")
                    .maybe(!compact, |row| {
                        row.child(hover_action_slot(
                            hovered,
                            SvgViewer::new(lucide::circle_plus()),
                            "Add bot",
                            move |event| {
                                event.stop_propagation();
                                BotEditorHost::add(station);
                            },
                        ))
                    }),
                )
                .into_element(),
            Self::Profile {
                profile,
                available,
                busy,
            } => {
                let id = profile.id;
                let on_run = move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    BotState::start(station, id);
                };
                let open_menu = available.then(|| {
                    EventHandler::from(move |from_down| {
                        show_sidebar_menu(
                            Menu::new()
                                .child(menu_item(
                                    SvgViewer::new(lucide::pencil()),
                                    "Edit bot",
                                    move || BotEditorHost::edit(station, id, false),
                                ))
                                .child(menu_separator(theme.peek().color(ColorRole::Border)))
                                .child(menu_item(
                                    SvgViewer::new(lucide::trash()),
                                    "Remove bot",
                                    move || BotEditorHost::edit(station, id, true),
                                )),
                            from_down,
                        );
                    })
                });

                let icon = BotIcon::for_profile(&profile);
                let mut row =
                    WorkspaceRow::new(profile.name, rect().maybe_child(icon.map(profile_icon)));
                if available {
                    row = row.trailing(hover_action_slot(
                        hovered && !busy,
                        SvgViewer::new(lucide::play()),
                        "Run bot",
                        on_run,
                    ));
                }

                with_sidebar_menu(
                    section_button()
                        .height(Size::px(height))
                        .focusable(false)
                        .child(WorktreeItem::content(row)),
                    open_menu,
                )
                .into_element()
            }
            Self::Status {
                profile,
                message,
                unknown,
            } => rect()
                .expanded()
                .horizontal()
                .cross_align(Alignment::Center)
                .content(Content::flex())
                .padding((0., 0., 0., 14.))
                .child(label().width(Size::flex(1.)).max_lines(2).text(message))
                .maybe(unknown, |row| {
                    row.child(
                        Button::new()
                            .flat()
                            .on_press(move |_| {
                                if let Some(profile) = profile {
                                    bots.write().bots.runs.remove(&profile);
                                }
                            })
                            .child("Hide"),
                    )
                })
                .into_element(),
            Self::Panel {
                tab,
                panel,
                title,
                profile_id,
                saved_icon,
                progress,
                activity,
                active,
                standalone,
                ..
            } => {
                let on_select = move |_| {
                    let mut state = radio.write();
                    let Some(target) = state.tab_mut(tab).filter(|tab| tab.panels.contains(panel))
                    else {
                        return;
                    };
                    target.activate_panel(panel);
                    state.switch_to_tab(tab);
                    drop(state);
                    if let Some(AgentActivity::Stopped(id)) = activity {
                        BotState::acknowledge_stop(station, id);
                    }

                    let route = Route::WorkspaceTab { tab_id: tab };
                    if router.current::<Route>() != route {
                        router.push(route);
                    }
                    panel.request_focus();
                };
                let on_close = move || {
                    radio.async_apply(if standalone {
                        AppAction::CloseTab { tab_id: tab }
                    } else {
                        AppAction::ClosePanel { tab_id: tab, panel }
                    })
                };
                let open_menu = move |from_down| {
                    show_sidebar_menu(
                        Menu::new().child(menu_item(
                            SvgViewer::new(lucide::x()),
                            "Close",
                            on_close,
                        )),
                        from_down,
                    );
                };

                let state = bots.read();
                let icon = state
                    .bots
                    .catalog
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .and_then(|catalog| catalog.profile(profile_id))
                    .map_or(saved_icon, BotIcon::for_profile);
                let activity = activity.filter(|_| !radio.read().exited_panels.contains(&panel));
                let indicator = match activity {
                    Some(AgentActivity::Stopped(id)) => {
                        (!state.bots.acknowledged_stops.contains(&id)).then(|| {
                            rect()
                                .width(Size::px(20.))
                                .height(Size::px(20.))
                                .center()
                                .child(
                                    rect()
                                        .width(Size::px(8.))
                                        .height(Size::px(8.))
                                        .corner_radius(4.)
                                        .background(theme.read().color(ColorRole::Secondary))
                                        .a11y_alt("Agent stopped"),
                                )
                                .into_element()
                        })
                    }
                    Some(AgentActivity::Working) if progress.is_none() => Some(
                        rect()
                            .width(Size::px(20.))
                            .height(Size::px(20.))
                            .center()
                            .child(CircularLoader::new().size(14.).a11y_alt("Agent working"))
                            .into_element(),
                    ),
                    _ => progress.map(|report| TerminalProgress { report }.into_element()),
                };
                let session_label = standalone.then(|| format!("Bot session: {title}"));
                let icon_width = if icon.is_some() {
                    PROFILE_ICON_SIZE + PANEL_ICON_GAP
                } else {
                    0.
                };
                WorktreeItem {
                    content: WorktreeItem::content(
                        rect()
                            .width(Size::fill())
                            .horizontal()
                            .cross_align(Alignment::Center)
                            .content(Content::flex())
                            .spacing(PANEL_ICON_GAP)
                            .maybe(standalone, |row| {
                                row.padding((0., 0., 0., RUN_TITLE_GUTTER - icon_width))
                            })
                            .maybe_child(icon.map(profile_icon))
                            .child(
                                label()
                                    .width(Size::flex(1.))
                                    .font_size(WorkspaceRow::WORKTREE_TITLE_SIZE)
                                    .maybe(!active, |label| {
                                        label.color(theme.read().color(ColorRole::TextSecondary))
                                    })
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .text(title),
                            )
                            .maybe_child(indicator),
                    )
                    .map(session_label, |row, label| row.a11y_alt(label))
                    .into_element(),
                    height,
                    indent: 0.,
                    active,
                    on_press: on_select.into(),
                    open_menu: open_menu.into(),
                }
                .into_element()
            }
        };

        let indent = match self {
            Self::Panel { indent, .. } => Some(*indent),
            _ => None,
        };
        let content = if let Some(indent) = indent {
            rect()
                .width(Size::fill())
                .height(Size::px(height))
                .horizontal()
                .content(Content::flex())
                .child(Self::branch_guide(
                    indent,
                    height,
                    theme.read().color(ColorRole::Border),
                ))
                .child(
                    rect()
                        .width(Size::flex(1.))
                        .height(Size::fill())
                        .child(content),
                )
                .into_element()
        } else {
            content
        };
        rect()
            .expanded()
            .on_pointer_enter(on_enter)
            .on_pointer_leave(on_leave)
            .child(content)
    }
}
