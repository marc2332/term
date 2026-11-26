use std::time::Duration;

use async_io::Timer;
use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use freya::radio::*;
use freya_drag_sheet::SnapReveal;

use crate::{
    ANDROID_BOTTOM_PADDING, KeyboardInset, MobileLayout, PAGE_PADDING,
    components::{
        modals::ModalHost,
        panel::AltHeld,
        panel_tabs::PanelTabs,
        tab_bar::TabBar,
        tab_content::{ExpandedPanel, TabContent},
        terminal_controls::TerminalControls,
        titlebar::Titlebar,
        welcome::{Welcome, remove_button},
    },
    shortcuts::{self, Shortcut},
    state::{AppAction, AppChannel, AppState, Axis, Modal},
    theme::AppTheme,
    workspace::{BackendContext, WorkspaceStation},
};

#[derive(Clone, Copy, PartialEq)]
pub struct WorkspaceViewport {
    pub compact: bool,
    pub drawer: State<bool>,
}

impl WorkspaceViewport {
    pub fn get() -> Self {
        consume_context()
    }

    pub fn try_get() -> Option<Self> {
        try_consume_context()
    }
}

#[derive(PartialEq, Clone)]
pub struct App {
    pub font_size: f32,
    pub font_family: Option<String>,
}

impl ComponentOwned for App {
    fn render(self) -> impl IntoElement {
        let Self {
            font_size,
            font_family,
        } = self;

        use_init_theme(AppTheme::dark);
        use_provide_context(move || {
            WorkspaceStation::get()
                .map(|station| station.0)
                .unwrap_or_else(|| RadioStation::create(AppState::new(font_size, font_family)))
        });
        let compact = use_hook(MobileLayout::get).0;
        let panel_scroll = use_scroll_controller(ScrollConfig::default);
        let mut drawer = use_state(|| false);
        use_provide_context(move || WorkspaceViewport { compact, drawer });
        let expanded_panel = ExpandedPanel(use_state(|| None));
        use_provide_context(move || expanded_panel);

        let mut radio = use_radio(AppChannel::Tabs);

        // Alt enables panel dragging.
        let mut alt_held = use_state(|| false);
        use_provide_context(move || AltHeld(alt_held));

        use_hook(move || {
            spawn(async move {
                loop {
                    Timer::after(Duration::from_secs(3)).await;
                    let backend = radio.read().backend.clone();
                    if let Some(backend) = backend
                        && let Some(error) = backend.error()
                    {
                        radio.write().notice = Some(error);
                    }
                }
            });

            // Keep worktree lists and diff stats fresh, one project at a time.
            spawn(async move {
                loop {
                    Timer::after(Duration::from_secs(30)).await;
                    radio.async_apply(AppAction::RefreshAllWorktrees);
                }
            });
        });

        let has_active_panel = {
            let state = radio.read();
            state
                .active_tab()
                .and_then(|tab| tab.panels.handle(tab.active_panel))
                .is_some()
        };
        let keyboard_height = use_hook(KeyboardInset::get)
            .map(|inset| (*inset.0.read()).max(0.))
            .unwrap_or(0.);
        let standalone = use_hook(BackendContext::get).is_none();
        let (show_welcome, notice) = {
            let state = radio.read();
            (
                !state.workspace_open || (state.tabs.is_empty() && state.projects.is_empty()),
                state.notice.clone(),
            )
        };

        let page_padding = if compact { 0. } else { PAGE_PADDING };

        rect()
            .expanded()
            .theme_font_size(TextRole::Content)
            .theme_color()
            .overflow(Overflow::Clip)
            .vertical()
            .content(Content::flex())
            .padding(Gaps::new(
                0.,
                0.,
                (keyboard_height - ANDROID_BOTTOM_PADDING).max(0.),
                0.,
            ))
            .on_global_key_down(move |e: Event<KeyboardEventData>| {
                if e.key == Key::Named(NamedKey::Alt) {
                    alt_held.set_if_modified(true);
                }
            })
            .on_global_key_up(move |e: Event<KeyboardEventData>| {
                if e.key == Key::Named(NamedKey::Alt) {
                    alt_held.set_if_modified(false);
                }
            })
            .on_key_down(move |e: Event<KeyboardEventData>| {
                if e.key == Key::Named(NamedKey::Escape) && *drawer.peek() {
                    drawer.set(false);
                    e.stop_propagation();
                    return;
                }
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
                        radio.write_channel(AppChannel::Tabs).modal = Some(Modal::AddProject);
                    }
                    Shortcut::NextTab => radio.write_channel(AppChannel::Tabs).next_tab(),
                    Shortcut::PrevTab => radio.write_channel(AppChannel::Tabs).prev_tab(),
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
                    Shortcut::ToggleSidebar => {
                        if cfg!(any(target_os = "android", feature = "simulate-android")) {
                            let open = *drawer.peek();
                            drawer.set(!open);
                        } else {
                            radio.write_channel(AppChannel::Tabs).toggle_sidebar();
                        }
                    }
                    Shortcut::Navigate(direction) => {
                        radio.write_channel(AppChannel::Tabs).navigate(direction);
                    }
                    Shortcut::IncreaseFontSize => {
                        radio.write_channel(AppChannel::Tabs).increase_font_size();
                    }
                    Shortcut::DecreaseFontSize => {
                        radio.write_channel(AppChannel::Tabs).decrease_font_size();
                    }
                    Shortcut::Copy | Shortcut::Paste => {}
                }
            })
            .maybe(standalone, |el| el.child(AppBackdrop))
            .child(
                rect()
                    .layer(Layer::OverlayLevel(3))
                    .child(ContextMenuViewer::new()),
            )
            .child(rect().layer(Layer::OverlayLevel(3)).child(ModalHost))
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .padding(page_padding)
                    .child(if compact {
                        SnapReveal {
                            open: drawer,
                            header_scroll: Some(panel_scroll),
                            label: "Tabs and devices",
                            header_height: 65.,
                            header: rect()
                                .expanded()
                                .horizontal()
                                .content(Content::flex())
                                .cross_align(Alignment::Center)
                                .padding((4., 6.))
                                .spacing(8.)
                                .child(
                                    rect()
                                        .width(Size::flex(1.))
                                        .height(Size::fill())
                                        .child(PanelTabs(panel_scroll)),
                                )
                                .child(
                                    Button::new()
                                        .flat()
                                        .enabled(has_active_panel)
                                        .on_press(move |event: Event<PressEventData>| {
                                            event.stop_propagation();
                                            drawer.set(false);
                                            expanded_panel.split(radio, Axis::Horizontal);
                                        })
                                        .ripple()
                                        .child(
                                            rect().a11y_alt("New horizontal panel").child(
                                                SvgViewer::new(lucide::plus())
                                                    .width(Size::px(20.))
                                                    .height(Size::px(20.))
                                                    .stroke((220, 220, 220)),
                                            ),
                                        ),
                                )
                                .into_element(),
                            behind: TabBar.into_element(),
                            front: rect()
                                .expanded()
                                .content(Content::flex())
                                .child(rect().width(Size::fill()).height(Size::flex(1.)).child(
                                    if show_welcome {
                                        Welcome.into_element()
                                    } else {
                                        TabContent.into_element()
                                    },
                                ))
                                .maybe(!show_welcome, |el| el.child(TerminalControls))
                                .into_element(),
                        }
                        .into_element()
                    } else if show_welcome {
                        rect()
                            .expanded()
                            .vertical()
                            .content(Content::flex())
                            .child(Titlebar::Standard)
                            .child(Welcome)
                            .into_element()
                    } else if radio.read().sidebar_collapsed {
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
                        .child(remove_button((200, 200, 200), move |_| {
                            radio.write_channel(AppChannel::Tabs).notice = None;
                        })),
                )
            })
    }
}

#[derive(PartialEq)]
pub(crate) struct AppBackdrop;

impl Component for AppBackdrop {
    fn render(&self) -> impl IntoElement {
        let theme = use_theme();
        let theme = theme.read();

        rect()
            .position(Position::new_absolute().left(0.).top(0.))
            .a11y_alt("Application backdrop")
            .interactive(false)
            .expanded()
            .background(
                LinearGradient::new()
                    .dither(true)
                    .angle(315.)
                    .stop((
                        *theme.get_var::<Color>(ColorRole::TextInverse.key()) * 1.08,
                        0.,
                    ))
                    .stop((
                        *theme.get_var::<Color>(ColorRole::Background.key()) * 1.08,
                        50.,
                    ))
                    .stop((
                        *theme.get_var::<Color>(ColorRole::SurfaceTertiary.key()) * 1.08,
                        100.,
                    )),
            )
    }
}
