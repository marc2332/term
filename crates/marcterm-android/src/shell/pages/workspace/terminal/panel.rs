use freya::prelude::*;
use freya::radio::*;
use freya::terminal::TerminalHandle;
use freya_gestures::LongPress;
use marcterm_ui::state::{AppAction, AppChannel, TabId};
use marcterm_ui::workspace::RemotePhase;
use marcterm_ui::{TerminalStatus, TerminalSurface};

use crate::shell::KeyboardControl;

#[derive(Clone, PartialEq)]
pub(super) struct Panel {
    pub panel_id: AccessibilityId,
    pub tab_id: TabId,
    pub handle: TerminalHandle,
    pub font_size: f32,
    pub font_family: Option<String>,
}

impl Panel {
    fn allows_focus(phase: Option<&RemotePhase>) -> bool {
        phase.is_none_or(|phase| matches!(phase, RemotePhase::Ready | RemotePhase::Exited))
    }
}

impl ComponentOwned for Panel {
    fn render(self) -> impl IntoElement {
        let Self {
            panel_id,
            tab_id,
            handle,
            font_size,
            font_family,
        } = self;

        let mut radio = use_radio(AppChannel::Tabs);
        let keyboard = use_hook(KeyboardControl::get);
        let terminal_id = use_reactive(&handle.id());
        TerminalSurface::use_track_focus(handle.clone(), panel_id);
        TerminalSurface::use_restore_focus(radio, tab_id, panel_id, move || {
            let id = *terminal_id.read();
            radio
                .read()
                .backend
                .as_ref()
                .is_none_or(|backend| Self::allows_focus(backend.phases.read().get(&id)))
        });

        let id = handle.id();
        let state = radio.read();
        let backend = state.backend.clone();
        let remote_phase = backend
            .as_ref()
            .and_then(|backend| backend.phases.read().get(&id).cloned());
        let preserved_grid = backend.as_ref().and_then(|backend| {
            backend
                .preserved
                .read()
                .contains(&id)
                .then(|| backend.grids.read().get(&id).copied().unwrap_or((24, 80)))
        });
        let observing = remote_phase == Some(RemotePhase::Observing);
        let tab = state.tab(tab_id);
        let close_bot_tab = tab.is_some_and(|tab| tab.is_standalone_bot());
        let fallback = backend
            .as_ref()
            .is_some_and(|backend| backend.agent_shell_fallbacks.read().contains(&id));
        let fallback_name = tab
            .filter(|_| fallback)
            .and_then(|tab| tab.panels.leaf(panel_id)?.agent())
            .and_then(|agent| agent.profile.as_ref().map(|profile| profile.name.clone()));
        let allow_focus = Self::allows_focus(remote_phase.as_ref());

        let menu_backend = backend.clone();
        let menu = move || {
            let on_press = move |_| {
                radio.async_apply(if close_bot_tab {
                    AppAction::CloseTab { tab_id }
                } else {
                    AppAction::ClosePanel {
                        tab_id,
                        panel: panel_id,
                    }
                })
            };

            Menu::new()
                .map(menu_backend.clone(), |el, backend| {
                    let on_press = move |_| {
                        if observing {
                            backend.take_control(id);
                        } else {
                            backend.toggle_preserve(id);
                        }
                    };

                    el.child(MenuItem::new().on_press(on_press).child(if observing {
                        "Take control"
                    } else if preserved_grid.is_some() {
                        "Fit terminal to panel"
                    } else {
                        "Preserve server size"
                    }))
                })
                .child(MenuItem::new().on_press(on_press).child("Close"))
        };
        let touch_menu = menu.clone();
        let on_press = move |_| {
            if allow_focus {
                panel_id.request_focus();
                if let Some(keyboard) = &keyboard {
                    keyboard.0.call(());
                }
            }
        };

        let on_secondary_down = move |_| ContextMenu::open_from_down(menu());

        let on_key_up = {
            let handle = handle.clone();
            move |event: Event<KeyboardEventData>| {
                if event.key == Key::Named(NamedKey::Shift) {
                    handle.shift_pressed(false);
                }
            }
        };

        let on_key_down = {
            let handle = handle.clone();
            move |event: Event<KeyboardEventData>| match &event.key {
                Key::Character(key)
                    if event
                        .modifiers
                        .contains(Modifiers::CONTROL | Modifiers::SHIFT)
                        && key.eq_ignore_ascii_case("c") =>
                {
                    if let Some(text) = handle.get_selected_text() {
                        Clipboard::set_text_deferred(text);
                    }
                }
                Key::Character(key)
                    if event
                        .modifiers
                        .contains(Modifiers::CONTROL | Modifiers::SHIFT)
                        && key.eq_ignore_ascii_case("v") =>
                {
                    let handle = handle.clone();
                    let read = Clipboard::get_text();
                    spawn(async move {
                        if let Ok(text) = read.await {
                            let _ = handle.paste(&text);
                        }
                    });
                }
                _ if allow_focus => TerminalSurface::forward_key(&handle, &event),
                _ => {}
            }
        };

        let on_long_press = move |_| ContextMenu::open(touch_menu());

        let shell_exited = state.exited_panels.contains(&panel_id)
            && !matches!(remote_phase, Some(RemotePhase::Failed(_)));
        let background = Color::from_rgb(10, 10, 10);

        LongPress::new(on_long_press).child(
            rect()
                .expanded()
                .layer(Layer::OverlayLevel(1))
                .padding((8., 0.))
                .overflow(Overflow::Clip)
                .background(background)
                .vertical()
                .content(Content::flex())
                .a11y_id(panel_id)
                .a11y_role(AccessibilityRole::Terminal)
                .a11y_focusable(allow_focus)
                .a11y_auto_focus(allow_focus)
                .on_press(on_press)
                .on_secondary_down(on_secondary_down)
                .on_key_up(on_key_up)
                .on_key_down(on_key_down)
                .maybe_child(
                    backend
                        .filter(|_| remote_phase == Some(RemotePhase::Connecting))
                        .map(|backend| {
                            rect()
                                .width(Size::fill())
                                .position(Position::new_absolute().top(0.).left(0.))
                                .layer(Layer::Relative(1))
                                .child(TerminalStatus {
                                    backend,
                                    terminal_id: id,
                                    phase: RemotePhase::Connecting,
                                })
                        }),
                )
                .maybe_child(fallback_name.map(|name| {
                    label()
                        .caption()
                        .text(format!("Shell fallback · {name}"))
                        .color((220, 180, 110))
                }))
                .child(TerminalSurface {
                    panel_id,
                    tab_id,
                    handle,
                    font_size,
                    font_family,
                    background,
                    allow_focus,
                    pointer_enabled: true,
                    wheel_zoom_modifier: None,
                    show_scrollbar: false,
                    preserved_grid,
                    shell_exited,
                }),
        )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.panel_id.0)
    }
}
