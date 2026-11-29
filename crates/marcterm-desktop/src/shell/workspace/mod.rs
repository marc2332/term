mod panel;
mod shortcuts;
mod tab_bar;
mod tab_content;
mod welcome;

use freya::prelude::*;
use freya::radio::*;
use marcterm_ui::ModalHost;
use marcterm_ui::state::{AppAction, AppChannel, Axis, Modal};

use crate::shell::workspace::{
    panel::AltHeld,
    shortcuts::Shortcut,
    tab_bar::TabBar,
    tab_content::{ExpandedPanel, TabContent},
    welcome::{Welcome, remove_button},
};
use crate::shell::{PAGE_PADDING, chrome::Titlebar, settings_window::SettingsModal};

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

#[derive(PartialEq)]
pub(super) struct DesktopWorkspace;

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

        let mut radio = use_radio(AppChannel::Tabs);

        // Alt enables panel dragging.
        let mut alt_held = use_state(|| false);
        use_provide_context(move || AltHeld(alt_held));

        let (show_welcome, notice) = {
            let state = radio.read();
            (
                !state.workspace_open || (state.tabs.is_empty() && state.projects.is_empty()),
                state.notice.clone(),
            )
        };

        let on_global_key_down = move |e: Event<KeyboardEventData>| {
            if e.key == Key::Named(NamedKey::Alt) {
                alt_held.set_if_modified(true);
            }
        };

        let on_global_key_up = move |e: Event<KeyboardEventData>| {
            if e.key == Key::Named(NamedKey::Alt) {
                alt_held.set_if_modified(false);
            }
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
                Shortcut::NextTab => radio.write().next_tab(),
                Shortcut::PrevTab => radio.write().prev_tab(),
                Shortcut::SplitVertical => expanded_panel.split(radio, Axis::Vertical),
                Shortcut::SplitHorizontal => expanded_panel.split(radio, Axis::Horizontal),
                Shortcut::ClosePanel => {
                    let panel = radio
                        .read()
                        .active_tab()
                        .map(|tab| (tab.id, tab.active_panel));
                    if let Some((tab_id, panel)) = panel {
                        radio.async_apply(AppAction::ClosePanel { tab_id, panel });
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
                                    .child(TabContent),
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
                            .panel(ResizablePanel::new(PanelSize::percent(100.)).child(TabContent))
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
