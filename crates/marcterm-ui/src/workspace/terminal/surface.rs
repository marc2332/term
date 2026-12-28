use std::borrow::Cow;

use freya::icons::lucide;
use freya::prelude::*;
use freya::radio::*;
use freya::terminal::*;

use crate::config::Config;
use crate::state::{AppAction, AppChannel, AppRadio, PanelNode, TabId};

#[derive(Clone, PartialEq)]
pub struct TerminalSurface {
    pub panel_id: AccessibilityId,
    pub tab_id: TabId,
    pub handle: TerminalHandle,
    pub font_size: f32,
    pub font_family: Option<String>,
    pub background: Color,
    pub allow_focus: bool,
    pub pointer_enabled: bool,
    pub ctrl_wheel_zoom: bool,
    pub show_scrollbar: bool,
    pub preserved_grid: Option<(u16, u16)>,
    pub shell_exited: bool,
}

impl ComponentOwned for TerminalSurface {
    fn render(self) -> impl IntoElement {
        let Self {
            panel_id,
            tab_id,
            handle,
            font_size,
            font_family,
            background,
            allow_focus,
            pointer_enabled,
            ctrl_wheel_zoom,
            show_scrollbar,
            preserved_grid,
            shell_exited,
        } = self;
        let mut radio = use_radio(AppChannel::Tabs);
        let mut cell_size = use_state(Size2D::zero);
        let mut terminal_area = use_state(Area::zero);
        let mut click_origin = use_state(|| None::<(usize, usize)>);
        let modifiers = use_hook(|| Platform::get().current_window().modifiers);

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

        let on_measured = move |(character_width, line_height)| {
            cell_size.set_if_modified(Size2D::new(character_width, line_height));
        };

        let on_sized = move |event: Event<SizedEventData>| {
            terminal_area.set_if_modified(event.area);
        };

        let on_mouse_down = {
            let handle = handle.clone();
            move |event: Event<MouseEventData>| {
                if allow_focus {
                    if let Some(tab) = radio.write().tab_mut(tab_id) {
                        tab.activate_panel(panel_id);
                    }
                    panel_id.request_focus();
                }
                if !pointer_enabled {
                    return;
                }
                if let Some((row, col)) = to_cell(event.global_location) {
                    click_origin.set_if_modified(Some((row as usize, col as usize)));
                    let selection_type = match EventsCombos::<()>::pressed(event.element_location) {
                        PressEventType::Double => SelectionType::Semantic,
                        PressEventType::Triple => SelectionType::Lines,
                        _ => SelectionType::Simple,
                    };
                    handle.mouse_down(row, col, to_button(event.button), selection_type);
                }
            }
        };

        let on_global_pointer_move = {
            let handle = handle.clone();
            move |event: Event<PointerEventData>| {
                if !pointer_enabled {
                    return;
                }
                let global = event.global_location();
                if !terminal_area.peek().to_f64().contains(global) && click_origin.peek().is_none()
                {
                    return;
                }
                if let Some((row, col)) = to_cell(global) {
                    handle.mouse_move(row, col);
                }
            }
        };

        let on_global_pointer_up = {
            let handle = handle.clone();
            move |event: Event<PointerEventData>| {
                let origin = *click_origin.peek();
                let Some(origin) = origin else {
                    return;
                };
                click_origin.set(None);
                match to_cell(event.global_location()) {
                    Some((row, col)) => {
                        let button = to_button(event.button());
                        handle.mouse_up(row, col, button);
                        if button == TerminalMouseButton::Left
                            && origin == (row as usize, col as usize)
                            && let Some(url) = handle.hyperlink_at(row, col)
                        {
                            Platform::get().open_url(url);
                        }
                    }
                    None => handle.release(),
                }
            }
        };

        let on_wheel = {
            let handle = handle.clone();
            move |event: Event<WheelEventData>| {
                if !pointer_enabled {
                    return;
                }
                if ctrl_wheel_zoom
                    && modifiers.peek().contains(Modifiers::CONTROL)
                    && event.delta_y.is_finite()
                    && event.delta_y != 0.
                    && event.source != WheelSource::Momentum
                {
                    if event.delta_y > 0. {
                        radio.write().increase_font_size();
                    } else {
                        radio.write().decrease_font_size();
                    }
                    event.stop_propagation();
                    return;
                }

                if let Some((row, column)) = to_cell(event.global_location) {
                    handle.wheel(event.delta_y, row, column);
                }
            }
        };

        let terminal = Terminal::new(handle)
            .font_family(
                font_family.map_or(Cow::Borrowed(Config::TERMINAL_FONT_FAMILY), Cow::Owned),
            )
            .background(background)
            .font_size(font_size)
            .on_measured(on_measured)
            .on_sized(on_sized)
            .on_mouse_down(on_mouse_down)
            .on_global_pointer_move(on_global_pointer_move)
            .on_global_pointer_up(on_global_pointer_up)
            .on_wheel(on_wheel);
        rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .overflow(Overflow::Clip)
            .maybe(shell_exited, |el| {
                el.child(shell_exited_overlay(radio, tab_id, panel_id))
            })
            .child(
                rect()
                    .expanded()
                    .child(if let Some((rows, columns)) = preserved_grid {
                        let cell = *cell_size.read();
                        ScrollView::new()
                            .expanded()
                            .scroll_with_arrows(false)
                            .show_scrollbar(show_scrollbar)
                            .child(
                                rect()
                                    .width(Size::px(
                                        columns as f32
                                            * (if cell.width > 0. {
                                                cell.width
                                            } else {
                                                font_size * 0.6
                                            })
                                            + 0.5,
                                    ))
                                    .height(Size::px(
                                        rows as f32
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
                    }),
            )
    }
}

impl TerminalSurface {
    pub fn forward_key(handle: &TerminalHandle, event: &Event<KeyboardEventData>) {
        if matches!(&event.key, Key::Named(NamedKey::Tab)) {
            event.prevent_default();
            event.stop_propagation();
        }
        let physical_enter = matches!(event.code, Code::Enter | Code::NumpadEnter);
        let ime_enter = event.code == Code::Unidentified
            && !event.modifiers.contains(Modifiers::CONTROL)
            && matches!(&event.key, Key::Character(text) if matches!(text.as_str(), "\n" | "\r\n"));
        let key = if physical_enter || ime_enter {
            &Key::Named(NamedKey::Enter)
        } else {
            &event.key
        };
        let _ = handle.write_key(key, event.modifiers);
    }

    pub fn use_track_focus(handle: TerminalHandle, panel_id: AccessibilityId) {
        let focused_id = Platform::get().current_window().focused_accessibility_id;
        use_side_effect({
            let handle = handle.clone();
            move || handle.focus_changed(*focused_id.read() == panel_id)
        });
        use_drop(move || handle.focus_changed(false));
    }

    pub fn use_restore_focus(
        radio: AppRadio,
        tab_id: TabId,
        panel_id: AccessibilityId,
        can_focus: impl Fn() -> bool + 'static,
    ) {
        let active = use_memo(move || {
            let can_focus = can_focus();
            let state = radio.read();
            can_focus
                && state.modal.is_none()
                && state
                    .active_tab()
                    .is_some_and(|tab| tab.id == tab_id && tab.active_panel == panel_id)
        });
        use_side_effect(move || {
            if *active.read() {
                panel_id.request_focus();
            }
        });
    }
}

/// Dim scrim with a centered card, shown when the panel's shell has exited.
fn shell_exited_overlay(mut radio: AppRadio, tab_id: TabId, panel_id: AccessibilityId) -> Rect {
    let on_press = move |_| {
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
    };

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
                        .text("The terminal process exited")
                        .subtitle()
                        .color((235, 235, 235)),
                )
                .child(
                    Button::new()
                        .on_press(on_press)
                        .color((230, 230, 230))
                        .child("Close panel"),
                ),
        )
}
