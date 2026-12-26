use freya::icons::lucide;
use freya::radio::*;
use freya::{prelude::*, terminal::*};

use crate::shell::chrome::menu::{menu_item, menu_separator};
use crate::shell::workspace::panel_chooser::SplitChooser;
use crate::shell::workspace::shortcuts::{self, Shortcut};
use crate::shell::workspace::tab_bar::drag_preview;
use crate::shell::workspace::tab_content::ExpandedPanel;
use crate::shell::workspace::{CtrlHeld, WorkspaceViewport};
use marcterm_ui::state::{AppAction, AppChannel, Axis, PanelNode, TabId};
use marcterm_ui::workspace::RemotePhase;
use marcterm_ui::{TerminalStatus, TerminalSurface};

#[derive(PartialEq, Clone)]
pub struct Panel {
    pub panel_id: AccessibilityId,
    pub tab_id: TabId,
    pub handle: TerminalHandle,
    pub font_size: f32,
    pub font_family: Option<String>,
}

/// Whether Alt is held, enabling panel dragging. Provided by the app root.
#[derive(Clone, Copy, PartialEq)]
pub struct AltHeld(pub State<bool>);

impl AltHeld {
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}

/// Payload for alt-dragging a panel onto another to swap them.
#[derive(PartialEq, Clone)]
struct PanelDrag(AccessibilityId);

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
        let station = use_radio_station();
        let expansion = use_hook(ExpandedPanel::get);
        let mut drop_hover = use_state(|| false);
        let drags = use_drag::<PanelDrag>();
        let alt_held = use_hook(AltHeld::get);
        let ctrl_held = use_hook(CtrlHeld::get);
        let settings_open = use_hook(WorkspaceViewport::get).settings_open;
        let theme = use_theme();
        let chooser = use_hook(SplitChooser::get);
        TerminalSurface::use_track_focus(handle.clone(), panel_id);
        TerminalSurface::use_restore_focus(radio, tab_id, panel_id, move || {
            !*settings_open.read()
                && !chooser
                    .0
                    .read()
                    .as_ref()
                    .is_some_and(|request| request.tab == tab_id)
        });

        let is_expanded =
            expansion.is_some_and(|panel| *panel.0.read() == Some((tab_id, panel_id)));
        let backend = radio.read().backend.clone();
        let fallback = backend
            .as_ref()
            .is_some_and(|backend| backend.agent_shell_fallbacks.read().contains(&handle.id()));
        let (is_active, has_multiple_panels, shell_exited, standalone, in_worktree, agent_name) = {
            let state = radio.read();
            let tab = state.tab(tab_id);
            (
                tab.is_some_and(|tab| tab.active_panel == panel_id),
                tab.is_some_and(|tab| !matches!(tab.panels, PanelNode::Leaf(..))),
                state.exited_panels.contains(&panel_id),
                tab.is_some_and(|tab| tab.is_standalone_bot()),
                tab.is_some_and(|tab| tab.worktree.is_some()),
                tab.filter(|_| fallback)
                    .and_then(|tab| tab.panels.leaf(panel_id)?.agent())
                    .and_then(|agent| agent.profile.as_ref().map(|profile| profile.name.clone())),
            )
        };
        let remote_phase = backend
            .as_ref()
            .and_then(|backend| backend.phases.read().get(&handle.id()).cloned());
        let preserved = backend
            .as_ref()
            .is_some_and(|backend| backend.preserved.read().contains(&handle.id()));
        let remote_grid = backend
            .as_ref()
            .and_then(|backend| backend.grids.read().get(&handle.id()).copied())
            .unwrap_or((24, 80));
        let terminal_id = handle.id();
        let remote_blocked = matches!(
            remote_phase,
            Some(
                RemotePhase::Connecting
                    | RemotePhase::TakingControl
                    | RemotePhase::Failed(_)
                    | RemotePhase::Observing
            )
        );
        let can_take_control = matches!(remote_phase, Some(RemotePhase::Observing));
        let separator_color = theme.read().color(ColorRole::Border);

        let open_menu: EventHandler<bool> = {
            let backend = backend.clone();
            (move |from_down: bool| {
                let separator = || menu_separator(separator_color);
                let on_close = move || {
                    radio.async_apply(if standalone {
                        AppAction::CloseTab { tab_id }
                    } else {
                        AppAction::ClosePanel {
                            tab_id,
                            panel: panel_id,
                        }
                    })
                };

                let on_split_horizontally =
                    move || chooser.split(radio, station, tab_id, panel_id, Axis::Horizontal);
                let on_split_vertically =
                    move || chooser.split(radio, station, tab_id, panel_id, Axis::Vertical);

                let menu = Menu::new()
                    .map(expansion, |el, ExpandedPanel(mut expanded_panel)| {
                        let on_activate = move || {
                            if is_expanded {
                                expanded_panel.set(None);
                            } else {
                                if let Some(tab) = radio.write().tab_mut(tab_id) {
                                    tab.activate_panel(panel_id);
                                }

                                expanded_panel.set(Some((tab_id, panel_id)));
                                panel_id.request_focus();
                            }
                        };

                        el.child(menu_item(
                            SvgViewer::new(if is_expanded {
                                lucide::minimize()
                            } else {
                                lucide::maximize()
                            }),
                            if is_expanded { "Shrink" } else { "Expand" },
                            on_activate,
                        ))
                    })
                    .maybe(!standalone, |menu| {
                        menu.child(separator())
                            .child(menu_item(
                                SvgViewer::new(lucide::square_split_vertical()),
                                if in_worktree {
                                    "Split Down"
                                } else {
                                    "Split vertically"
                                },
                                on_split_vertically,
                            ))
                            .child(menu_item(
                                SvgViewer::new(lucide::square_split_horizontal()),
                                if in_worktree {
                                    "Split Right"
                                } else {
                                    "Split horizontally"
                                },
                                on_split_horizontally,
                            ))
                    })
                    .map(backend.clone(), |el, backend| {
                        let el = el.child(separator());
                        if can_take_control {
                            let on_take_control = move || backend.take_control(terminal_id);

                            el.child(menu_item(
                                SvgViewer::new(lucide::monitor()),
                                "Take control",
                                on_take_control,
                            ))
                        } else {
                            let on_activate = move || backend.toggle_preserve(terminal_id);

                            el.child(menu_item(
                                SvgViewer::new(lucide::monitor()),
                                if preserved {
                                    "Fit terminal to panel"
                                } else {
                                    "Preserve server size"
                                },
                                on_activate,
                            ))
                        }
                    })
                    .child(separator())
                    .child(menu_item(SvgViewer::new(lucide::x()), "Close", on_close));
                if from_down {
                    ContextMenu::open_from_down(menu);
                } else {
                    ContextMenu::open(menu);
                }
            })
            .into()
        };
        let on_press = move |_| {
            if let Some(tab) = radio.write().tab_mut(tab_id) {
                tab.activate_panel(panel_id);
            }
            panel_id.request_focus();
        };

        let on_secondary_down = {
            let open_menu = open_menu.clone();
            move |_: Event<PressEventData>| open_menu.call(true)
        };

        let on_key_up = {
            let handle = handle.clone();
            move |e: Event<KeyboardEventData>| {
                if e.key == Key::Named(NamedKey::Shift) {
                    handle.shift_pressed(false);
                }
            }
        };

        let on_key_down = {
            let handle = handle.clone();
            move |e: Event<KeyboardEventData>| {
                if e.key == Key::Named(NamedKey::Escape)
                    && let Some(ExpandedPanel(mut expanded_panel)) = expansion
                    && *expanded_panel.peek() == Some((tab_id, panel_id))
                {
                    e.prevent_default();
                    e.stop_propagation();
                    expanded_panel.set(None);
                    return;
                }

                match shortcuts::resolve(&e) {
                    Some(Shortcut::Copy) => {
                        if let Some(text) = handle.get_selected_text() {
                            Clipboard::set_text_deferred(text);
                        }
                    }
                    Some(Shortcut::Paste) => {
                        let handle = handle.clone();
                        let read = Clipboard::get_text();
                        spawn(async move {
                            if let Ok(text) = read.await {
                                let _ = handle.paste(&text);
                            }
                        });
                    }
                    Some(_) => {}
                    None => {
                        if !remote_blocked && !shortcuts::reserved_for_app(e.modifiers) {
                            TerminalSurface::forward_key(&handle, &e);
                        }
                    }
                }
            }
        };

        let on_drop = move |drag: PanelDrag| {
            radio.async_apply(AppAction::SwapPanels {
                tab_id,
                first: drag.0,
                second: panel_id,
            });
        };

        let on_drag_over = move |over: bool| drop_hover.set_if_modified(over);

        let alt_held = alt_held.is_some_and(|alt| *alt.0.read());
        let drag_active = alt_held || drags.peek().is_some();
        let drop_hovered = *drop_hover.read();
        let background_color: Color = if drop_hovered {
            (28, 28, 28).into()
        } else if is_active {
            (10, 10, 10).into()
        } else {
            (15, 15, 15).into()
        };
        let border = if drop_hovered {
            Border::new().fill((160, 160, 160)).width(2.0)
        } else if has_multiple_panels && is_active {
            Border::new().fill((70, 70, 70)).width(2.0)
        } else {
            Border::new().fill(Color::TRANSPARENT).width(2.0)
        };

        let title = {
            let terminal = handle.term();
            if terminal.title.is_empty() {
                "terminal".into()
            } else {
                terminal.title.clone()
            }
        };

        let panel = rect()
            .expanded()
            .layer(Layer::Relative(1))
            .padding(9.)
            .corner_radius(14.)
            .overflow(Overflow::Clip)
            .shadow((0., 2., 8., 0., Color::from_argb(60, 0, 0, 0)))
            .background(background_color)
            .border(border)
            .vertical()
            .content(Content::flex())
            .spacing(6.)
            .a11y_id(panel_id)
            .a11y_role(AccessibilityRole::Terminal)
            .a11y_focusable(true)
            .a11y_auto_focus(is_active)
            .on_press(on_press)
            .on_secondary_down(on_secondary_down)
            .on_key_up(on_key_up)
            .on_key_down(on_key_down)
            .maybe_child(
                backend
                    .zip(remote_phase.as_ref())
                    .filter(|(_, phase)| phase.notice().is_some())
                    .map(|(backend, phase)| {
                        rect()
                            .width(Size::fill())
                            .maybe(*phase == RemotePhase::Connecting, |el| {
                                el.position(Position::new_absolute().left(0.).top(0.))
                                    .layer(Layer::Relative(1))
                            })
                            .child(TerminalStatus {
                                backend,
                                terminal_id,
                                phase: phase.clone(),
                            })
                    }),
            )
            .maybe_child(agent_name.map(|name| {
                label()
                    .caption()
                    .text(format!("Shell fallback · {name}"))
                    .color((220, 180, 110))
            }))
            .child(TerminalSurface {
                panel_id,
                tab_id,
                handle: handle.clone(),
                font_size,
                font_family,
                background: background_color,
                allow_focus: true,
                pointer_enabled: !drag_active,
                wheel_zoom_modifier: Some(ctrl_held.0),
                show_scrollbar: true,
                preserved_grid: preserved.then_some(remote_grid),
                shell_exited: shell_exited && !matches!(remote_phase, Some(RemotePhase::Failed(_))),
            });

        DragZone::new(PanelDrag(panel_id))
            .child(
                DropZone::new(on_drop)
                    .on_drag_over(on_drag_over)
                    .child(panel),
            )
            .drag_threshold(if alt_held { 4. } else { f64::INFINITY })
            .maybe(alt_held, |el| {
                el.drag_element(
                    drag_preview(
                        label()
                            .text(title)
                            .theme_font_size(TextRole::Control)
                            .color((230, 230, 230))
                            .max_lines(1),
                    )
                    .width(Size::auto())
                    .rounded_full()
                    .padding((6., 14.)),
                )
            })
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.panel_id.0)
    }
}
