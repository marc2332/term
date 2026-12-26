mod bot_profiles;
mod panel;
mod panel_chooser;
mod shortcuts;
mod tab_bar;
mod tab_content;
mod welcome;

use freya::prelude::*;
use freya::radio::*;
use freya::router::{Outlet, RouterContext};
use marcterm_ui::ModalHost;
use marcterm_ui::remote::ClientContext;
use marcterm_ui::state::{AppAction, AppChannel, AppStation, Axis, BotState, Modal};
use marcterm_ui::workspace::ServerWorkspace;

use crate::shell::workspace::{
    bot_profiles::BotEditorHost,
    panel::AltHeld,
    panel_chooser::SplitChooser,
    shortcuts::Shortcut,
    tab_bar::TabBar,
    tab_content::ExpandedPanel,
    welcome::{Welcome, remove_button},
};
use crate::shell::{PAGE_PADDING, chrome::Titlebar, routes::Route, settings_window::SettingsModal};

pub(super) use tab_content::{EmptyTab, TabContent};

#[derive(Clone, Copy, PartialEq)]
pub struct WorkspaceViewport {
    pub sidebar_collapsed: State<bool>,
    pub settings_open: State<bool>,
}

impl WorkspaceViewport {
    pub fn get() -> Self {
        consume_context()
    }
}

#[derive(Clone, Copy)]
struct CtrlHeld(State<bool>);

impl CtrlHeld {
    fn get() -> Self {
        consume_context()
    }
}

#[derive(PartialEq)]
pub(super) struct WorkspacePage;

impl Component for WorkspacePage {
    fn render(&self) -> impl IntoElement {
        let context = use_hook(ClientContext::get);

        let workspace = context
            .read()
            .current()
            .and_then(|device| device.workspace.clone());

        rect().expanded().map(workspace, |el, workspace| {
            el.child(ServerWorkspace {
                workspace,
                child: DesktopWorkspace.into_element(),
            })
        })
    }
}

#[derive(PartialEq)]
struct DesktopWorkspace;

impl Component for DesktopWorkspace {
    fn render(&self) -> impl IntoElement {
        let mut sidebar_collapsed = use_state(|| false);
        let settings_open = use_state(|| false);
        use_provide_context(move || WorkspaceViewport {
            sidebar_collapsed,
            settings_open,
        });
        let expanded_panel = ExpandedPanel(use_state(|| None));
        use_provide_context(move || expanded_panel);
        let chooser = SplitChooser(use_state(|| None));
        use_provide_context(move || chooser);
        let mut radio = use_radio(AppChannel::Tabs);
        let bots = use_radio(AppChannel::Bots);
        let station: AppStation = use_radio_station();
        let router = use_hook(RouterContext::get);
        use_side_effect(move || BotState::ensure_catalog(station));
        use_side_effect(move || chooser.reconcile(radio));
        use_side_effect(move || BotState::reconcile(radio, bots));
        let mut previous_route = None;
        use_side_effect(move || {
            let route = router.current::<Route>();
            if !route.is_workspace() {
                return;
            }

            let state = radio.read();
            let active_tab = state.active_tab().map(|tab| tab.id);
            let requested_tab = route.tab_id();
            // A new route selects its tab, while model changes update the current route.
            let select_tab = if previous_route != Some(route) {
                requested_tab
                    .filter(|&tab_id| active_tab != Some(tab_id) && state.tab(tab_id).is_some())
            } else {
                None
            };
            drop(state);

            previous_route = Some(route);
            if let Some(tab_id) = select_tab {
                radio.write().switch_to_tab(tab_id);
            } else if active_tab != requested_tab {
                let target =
                    active_tab.map_or(Route::Workspace, |tab_id| Route::WorkspaceTab { tab_id });
                previous_route = Some(target);
                router.replace(target);
            }
        });

        // Alt enables panel dragging.
        let mut alt_held = use_state(|| false);
        use_provide_context(move || AltHeld(alt_held));
        let mut ctrl_held = use_state(|| false);
        use_provide_context(move || CtrlHeld(ctrl_held));
        let window_focused = use_hook(|| Platform::get().current_window().is_app_focused);
        let mut was_focused = *window_focused.peek();
        use_side_effect(move || {
            let focused = *window_focused.read();
            if !focused {
                ctrl_held.set_if_modified(false);
            } else if !was_focused {
                BotState::acknowledge_stopped(station);
            }
            was_focused = focused;
        });

        let (show_welcome, notice) = {
            let state = radio.read();
            (!state.workspace_open, state.notice.clone())
        };

        let on_global_key_down = move |e: Event<KeyboardEventData>| match e.key {
            Key::Named(NamedKey::Alt) => alt_held.set_if_modified(true),
            Key::Named(NamedKey::Control) => ctrl_held.set_if_modified(true),
            _ => {}
        };

        let on_global_key_up = move |e: Event<KeyboardEventData>| match e.key {
            Key::Named(NamedKey::Alt) => alt_held.set_if_modified(false),
            Key::Named(NamedKey::Control) => ctrl_held.set_if_modified(false),
            _ => {}
        };

        let on_key_down = move |e: Event<KeyboardEventData>| {
            let Some(shortcut) = shortcuts::resolve(&e) else {
                return;
            };
            match shortcut {
                Shortcut::NewTab => radio.async_apply(AppAction::OpenTab),
                Shortcut::CloseTab => {
                    let tab_id = radio.read().active_tab().map(|tab| tab.id);
                    if let Some(tab_id) = tab_id {
                        radio.async_apply(AppAction::CloseTab { tab_id });
                    }
                }
                Shortcut::AddProject => {
                    radio.write().modal = Some(Modal::AddProject);
                }
                Shortcut::NextTab | Shortcut::PrevTab => {
                    let active_tab = {
                        let mut state = radio.write();
                        if shortcut == Shortcut::NextTab {
                            state.next_tab();
                        } else {
                            state.prev_tab();
                        }
                        state.active_tab().map(|tab| tab.id)
                    };
                    if let Some(tab_id) = active_tab {
                        router.push(Route::WorkspaceTab { tab_id });
                    }
                }
                Shortcut::SplitVertical | Shortcut::SplitHorizontal => {
                    let target = station
                        .peek()
                        .active_tab()
                        .map(|tab| (tab.id, tab.active_panel));
                    if let Some((tab, panel)) = target {
                        let axis = if shortcut == Shortcut::SplitHorizontal {
                            Axis::Horizontal
                        } else {
                            Axis::Vertical
                        };
                        chooser.split(radio, station, tab, panel, axis);
                    }
                }
                Shortcut::ClosePanel => {
                    let action = station.peek().active_tab().map(|tab| {
                        if tab.worktree.is_none() && tab.panels.agent().is_some() {
                            AppAction::CloseTab { tab_id: tab.id }
                        } else {
                            AppAction::ClosePanel {
                                tab_id: tab.id,
                                panel: tab.active_panel,
                            }
                        }
                    });
                    if let Some(action) = action {
                        radio.async_apply(action);
                    }
                }
                Shortcut::ToggleSidebar => sidebar_collapsed.toggle(),
                Shortcut::Navigate(direction) => {
                    radio.write().navigate(direction);
                }
                Shortcut::IncreaseFontSize => {
                    radio.write().increase_font_size();
                }
                Shortcut::DecreaseFontSize => {
                    radio.write().decrease_font_size();
                }
                Shortcut::Copy | Shortcut::Paste => {}
            }
        };

        rect()
            .expanded()
            .theme_font_size(TextRole::Content)
            .theme_color()
            .overflow(Overflow::Clip)
            .vertical()
            .content(Content::flex())
            .on_global_key_down(on_global_key_down)
            .on_global_key_up(on_global_key_up)
            .on_key_down(on_key_down)
            .child(
                rect()
                    .layer(Layer::OverlayLevel(3))
                    .child(ContextMenuViewer::new()),
            )
            .child(
                rect()
                    .layer(Layer::OverlayLevel(3))
                    .child(ModalHost)
                    .child(BotEditorHost)
                    .child(SettingsModal {
                        open: settings_open,
                    }),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .padding(PAGE_PADDING)
                    .child(if show_welcome {
                        rect()
                            .expanded()
                            .vertical()
                            .content(Content::flex())
                            .child(Titlebar::Standard)
                            .child(Welcome)
                            .into_element()
                    } else if *sidebar_collapsed.read() {
                        rect()
                            .expanded()
                            .horizontal()
                            .child(
                                rect()
                                    .width(Size::px(44.))
                                    .height(Size::fill())
                                    .child(TabBar),
                            )
                            .child(
                                rect()
                                    .width(Size::flex(1.))
                                    .height(Size::fill())
                                    .child(Outlet::<Route>::new()),
                            )
                            .into_element()
                    } else {
                        ResizableContainer::new()
                            .direction(Direction::Horizontal)
                            .panel(
                                ResizablePanel::new(PanelSize::px(264.))
                                    .min_size(138.)
                                    .child(TabBar),
                            )
                            .panel(
                                ResizablePanel::new(PanelSize::percent(100.))
                                    .child(Outlet::<Route>::new()),
                            )
                            .into_element()
                    }),
            )
            .map(notice, |el, notice| {
                let on_activate = move |_| {
                    radio.write().notice = None;
                };

                el.child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .cross_align(Alignment::Center)
                        .spacing(8.)
                        .padding(8.)
                        .background((45, 30, 30))
                        .child(
                            label()
                                .text(notice)
                                .theme_font_size(TextRole::Control)
                                .color((235, 180, 180))
                                .max_lines(2),
                        )
                        .child(remove_button((200, 200, 200), on_activate)),
                )
            })
    }
}
