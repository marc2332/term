use freya::icons::lucide;
use freya::radio::*;
use freya::{prelude::*, terminal::*};

use crate::KeyboardControl;
use crate::components::app::WorkspaceViewport;
use crate::components::tab_bar::{drag_preview, menu_item, menu_separator};
use crate::components::tab_content::ExpandedPanel;
use crate::components::terminal_status::TerminalStatus;
use crate::config::Config;
use crate::gestures::LongPress;
use crate::shortcuts::{self, Shortcut};
use crate::state::{AppAction, AppChannel, AppRadio, Axis, PanelNode, TabId};
use crate::workspace::RemotePhase;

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
    pub fn get() -> Self {
        consume_context()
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

        let viewport = use_hook(WorkspaceViewport::get);
        let compact = viewport.compact;
        let mut radio = use_radio(AppChannel::Tabs);
        let expansion = use_hook(ExpandedPanel::get);
        let mut expanded_panel = expansion.0;
        let is_expanded = *expanded_panel.read() == Some((tab_id, panel_id));

        let mut cell_size = use_state(Size2D::zero);
        let mut terminal_area = use_state(Area::zero);
        let mut is_pressed = use_state(|| false);
        let mut click_origin = use_state(|| None::<(usize, usize)>);
        let mut drop_hover = use_state(|| false);
        let drags = use_drag::<PanelDrag>();
        let alt_held = *use_hook(AltHeld::get).0.read();
        let drag_active = move || alt_held || drags.peek().is_some();

        // Global cursor point to terminal cell, clamped to the terminal area.
        let to_cell = move |global: CursorPoint| -> Option<(f32, f32)> {
            let cell = cell_size.peek().to_f64();
            if cell.is_empty() {
                return None;
            }
            let area = terminal_area.peek().to_f64();
            let local_x =
                (global.x - area.min_x()).clamp(0.0, (area.width() - cell.width).max(0.0));
            let local_y =
                (global.y - area.min_y()).clamp(0.0, (area.height() - cell.height).max(0.0));
            Some((
                (local_y / cell.height) as f32,
                (local_x / cell.width) as f32,
            ))
        };

        let to_button = |button: Option<MouseButton>| match button {
            Some(MouseButton::Middle) => TerminalMouseButton::Middle,
            Some(MouseButton::Right) => TerminalMouseButton::Right,
            _ => TerminalMouseButton::Left,
        };

        let (is_active, has_multiple_panels, shell_exited) = {
            let state = radio.read();
            let tab = state.tab(tab_id);
            (
                tab.is_some_and(|tab| tab.active_panel == panel_id),
                tab.is_some_and(|tab| !matches!(tab.panels, PanelNode::Leaf(..))),
                state.exited_panels.contains(&panel_id),
            )
        };
        let backend = radio.read().backend.clone();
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
        let allow_focus =
            !cfg!(any(target_os = "android", feature = "simulate-android")) || !remote_blocked;
        let can_take_control = matches!(remote_phase, Some(RemotePhase::Observing));
        let control_backend = backend.clone();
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

        let can_split = !cfg!(any(target_os = "android", feature = "simulate-android"));
        let separator_color = *use_theme().read().get_var::<Color>(ColorRole::Border.key());
        let open_menu: EventHandler<bool> = (move |from_down: bool| {
            let separator = || menu_separator(separator_color);
            let menu = Menu::new()
                .maybe(!compact, |el| {
                    el.child(menu_item(
                        SvgViewer::new(if is_expanded {
                            lucide::minimize()
                        } else {
                            lucide::maximize()
                        }),
                        if is_expanded { "Shrink" } else { "Expand" },
                        move || {
                            if is_expanded {
                                expanded_panel.set(None);
                            } else {
                                if let Some(tab) = radio.write().tab_mut(tab_id) {
                                    tab.activate_panel(panel_id);
                                }

                                expanded_panel.set(Some((tab_id, panel_id)));
                            }
                        },
                    ))
                })
                .maybe(can_split, |el| {
                    el.maybe(!compact, |el| el.child(separator()))
                        .child(menu_item(
                            SvgViewer::new(lucide::square_split_vertical()),
                            "Split vertically",
                            move || expansion.split(radio, Axis::Vertical),
                        ))
                        .child(menu_item(
                            SvgViewer::new(lucide::square_split_horizontal()),
                            "Split horizontally",
                            move || expansion.split(radio, Axis::Horizontal),
                        ))
                })
                .map(backend.clone(), |el, backend| {
                    let el = el.maybe(!compact || can_split, |el| el.child(separator()));
                    if can_take_control {
                        el.child(menu_item(
                            SvgViewer::new(lucide::monitor()),
                            "Take control",
                            move || backend.take_control(terminal_id),
                        ))
                    } else {
                        el.child(menu_item(
                            SvgViewer::new(lucide::monitor()),
                            if preserved {
                                "Fit terminal to panel"
                            } else {
                                "Preserve server size"
                            },
                            move || backend.toggle_preserve(terminal_id),
                        ))
                    }
                })
                .maybe(!compact || can_split || backend.is_some(), |el| {
                    el.child(separator())
                })
                .child(menu_item(SvgViewer::new(lucide::x()), "Close", move || {
                    radio.async_apply(AppAction::ClosePanel {
                        tab_id,
                        panel: panel_id,
                    })
                }));
            if from_down {
                ContextMenu::open_from_down(menu);
            } else {
                ContextMenu::open(menu);
            }
        })
        .into();
        let panel = rect()
            .expanded()
            .layer(if compact {
                Layer::OverlayLevel(1)
            } else {
                Layer::Relative(1)
            })
            .padding(if compact {
                Gaps::new(8., 0., 8., 0.)
            } else {
                Gaps::new_all(8.)
            })
            .corner_radius(if compact { 0. } else { 14. })
            .overflow(Overflow::Clip)
            .shadow((0., 2., 8., 0., Color::from_argb(60, 0, 0, 0)))
            .background(background_color)
            .border((!compact).then_some(border))
            .vertical()
            .content(Content::flex())
            .spacing(6.)
            .a11y_id(panel_id)
            .a11y_role(AccessibilityRole::Terminal)
            .a11y_focusable(allow_focus)
            .a11y_auto_focus(is_active && allow_focus)
            .on_press(move |_| {
                if !allow_focus {
                    return;
                }
                if let Some(tab) = radio.write().tab_mut(tab_id) {
                    tab.activate_panel(panel_id);
                }
                if let Some(keyboard) = KeyboardControl::get() {
                    keyboard.0.call(());
                } else {
                    #[cfg(target_os = "android")]
                    {
                        use freya::android::AndroidExt;
                        if let Err(error) = Platform::get().show_keyboard() {
                            radio.write().notice =
                                Some(format!("Could not open keyboard: {error}"));
                        }
                    }
                }
            })
            .on_secondary_down({ let open_menu = open_menu.clone(); move |_: Event<PressEventData>| open_menu.call(true) })
            .on_key_up({
                let handle = handle.clone();
                move |e: Event<KeyboardEventData>| {
                    if e.key == Key::Named(NamedKey::Shift) {
                        handle.shift_pressed(false);
                    }
                }
            })
            .on_key_down({
                let handle = handle.clone();
                move |e: Event<KeyboardEventData>| {
                    if e.key == Key::Named(NamedKey::Escape)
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
                            if remote_blocked {
                                return;
                            }
                            if matches!(&e.key, Key::Named(NamedKey::Tab)) {
                                e.prevent_default();
                                e.stop_propagation();
                            }
                            // Cmd combos never reach the shell on macOS.
                            if !shortcuts::reserved_for_app(e.modifiers) {
                                let physical_enter = matches!(e.code, Code::Enter | Code::NumpadEnter);
                                let ime_enter = e.code == Code::Unidentified
                                    && !e.modifiers.contains(Modifiers::CONTROL)
                                    && matches!(&e.key, Key::Character(text) if matches!(text.as_str(), "\n" | "\r\n"));
                                let key = if physical_enter || ime_enter {
                                    Key::Named(NamedKey::Enter)
                                } else {
                                    e.key.clone()
                                };
                                let _ = handle.write_key(&key, e.modifiers);
                            }
                        }
                    }
                }
            })
            .maybe_child(
                control_backend
                    .zip(remote_phase.as_ref())
                    .filter(|(_, phase)| !compact && phase.notice().is_some())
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
            .child({
                let mut terminal =
                    Terminal::new(handle.clone()).font_family(Config::TERMINAL_FONT_FAMILY);
                if let Some(font_family) = font_family
                    && font_family != Config::TERMINAL_FONT_FAMILY
                {
                    terminal = terminal.font_family(font_family);
                }

                let terminal = terminal
                    .background(background_color)
                    .font_size(font_size)
                    .on_measured(move |(character_width, line_height)| {
                        cell_size.set_if_modified(Size2D::new(character_width, line_height));
                    })
                    .on_sized(move |event: Event<SizedEventData>| {
                        terminal_area.set_if_modified(event.area);
                    })
                    .on_mouse_down({
                        let handle = handle.clone();
                        move |event: Event<MouseEventData>| {
                            if allow_focus
                                && let Some(tab) = radio.write().tab_mut(tab_id)
                            {
                                tab.activate_panel(panel_id);
                            }
                            if drag_active() {
                                return;
                            }
                            if let Some((row, col)) = to_cell(event.global_location) {
                                is_pressed.set(true);
                                click_origin.set(Some((row as usize, col as usize)));
                                let selection_type =
                                    match EventsCombos::<()>::pressed(event.element_location) {
                                        PressEventType::Double => SelectionType::Semantic,
                                        PressEventType::Triple => SelectionType::Lines,
                                        _ => SelectionType::Simple,
                                    };
                                handle.mouse_down(
                                    row,
                                    col,
                                    to_button(event.button),
                                    selection_type,
                                );
                            }
                        }
                    })
                    .on_global_pointer_move({
                        let handle = handle.clone();
                        move |event: Event<PointerEventData>| {
                            if drag_active() {
                                return;
                            }
                            let global = event.global_location();
                            if !terminal_area.peek().to_f64().contains(global)
                                && !*is_pressed.peek()
                            {
                                return;
                            }
                            if let Some((row, col)) = to_cell(global) {
                                handle.mouse_move(row, col);
                            }
                        }
                    })
                    .on_global_pointer_up({
                        let handle = handle.clone();
                        move |event: Event<PointerEventData>| {
                            if !*is_pressed.peek() {
                                return;
                            }
                            is_pressed.set(false);
                            let origin = *click_origin.peek();
                            click_origin.set(None);
                            match to_cell(event.global_location()) {
                                Some((row, col)) => {
                                    let button = to_button(event.button());
                                    handle.mouse_up(row, col, button);
                                    if button == TerminalMouseButton::Left
                                        && origin == Some((row as usize, col as usize))
                                        && let Some(url) = handle.hyperlink_at(row, col)
                                    {
                                        let _ = open::that(url);
                                    }
                                }
                                None => handle.release(),
                            }
                        }
                    })
                    .on_wheel(move |event: Event<WheelEventData>| {
                        if drag_active() {
                            return;
                        }
                        if let Some((row, column)) = to_cell(event.global_location) {
                            handle.wheel(event.delta_y, row, column);
                        }
                    });
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .overflow(Overflow::Clip)
                    .maybe(
                        shell_exited
                            && !matches!(
                                remote_phase,
                                Some(RemotePhase::Failed(_))
                            ),
                        |el| el.child(shell_exited_overlay(radio, tab_id, panel_id)),
                    )
                    .child(rect().expanded().child(if preserved {
                        let cell = *cell_size.read();
                        ScrollView::new()
                            .expanded()
                            .scroll_with_arrows(false)
                            .show_scrollbar(!compact)
                            .child(
                                rect()
                                    .width(Size::px(
                                        remote_grid.1 as f32
                                            * (if cell.width > 0. {
                                                cell.width
                                            } else {
                                                font_size * 0.6
                                            })
                                            + 0.5,
                                    ))
                                    .height(Size::px(
                                        remote_grid.0 as f32
                                            * (if cell.height > 0. {
                                                cell.height
                                            } else {
                                                font_size * 1.2
                                            })
                                            + 0.5,
                                    ))
                                    .child(terminal),
                            )
                            .into_element()
                    } else {
                        terminal.into_element()
                    }))
            });

        DragZone::new(PanelDrag(panel_id))
            .enabled(!compact)
            .child(
                DropZone::new(move |drag: PanelDrag| {
                    radio.async_apply(AppAction::SwapPanels {
                        tab_id,
                        first: drag.0,
                        second: panel_id,
                    });
                })
                .on_drag_over(move |over: bool| drop_hover.set_if_modified(over))
                .child(
                    LongPress::new(move |_| open_menu.call(false))
                        .enabled(compact)
                        .child(panel),
                ),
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

/// Dim scrim with a centered card, shown when the panel's shell has exited.
fn shell_exited_overlay(mut radio: AppRadio, tab_id: TabId, panel_id: AccessibilityId) -> Rect {
    rect()
        .position(Position::new_absolute().left(0.).top(0.))
        .layer(Layer::Relative(1))
        .expanded()
        .center()
        .corner_radius(6.)
        .background(Color::from_argb(150, 5, 5, 5))
        .child(
            rect()
                .vertical()
                .cross_align(Alignment::Center)
                .spacing(12.)
                .padding((22., 30.))
                .corner_radius(14.)
                .background((24, 24, 24))
                .border(Border::new().fill((70, 70, 70)).width(1.))
                .shadow((0., 4., 18., 0., Color::from_argb(140, 0, 0, 0)))
                .child(
                    SvgViewer::new(lucide::unplug())
                        .width(Size::px(28.))
                        .height(Size::px(28.))
                        .stroke((220, 220, 220)),
                )
                .child(
                    label()
                        .text("The shell exited")
                        .subtitle()
                        .color((235, 235, 235)),
                )
                .child(
                    Button::new()
                        .on_press(move |_| {
                            let is_last_panel = radio
                                .read()
                                .tab(tab_id)
                                .is_some_and(|tab| matches!(tab.panels, PanelNode::Leaf(..)));
                            if is_last_panel {
                                radio.async_apply(AppAction::CloseTab { tab_id });
                            } else {
                                radio.async_apply(AppAction::ClosePanel {
                                    tab_id,
                                    panel: panel_id,
                                });
                            }
                        })
                        .color((230, 230, 230))
                        .child("Close panel"),
                ),
        )
}
