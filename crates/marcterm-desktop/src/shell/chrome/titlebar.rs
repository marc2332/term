use freya::icons::lucide;
use freya::prelude::*;

use crate::shell::devices::switcher::DevicePicker;

#[derive(PartialEq)]
pub enum Titlebar {
    Compact,
    Standard,
    WithDevicePicker,
}

#[derive(Clone, Copy, PartialEq)]
enum PickerDrag {
    Idle,
    Pressed(CursorPoint),
    Dragging,
}

impl Component for Titlebar {
    fn render(&self) -> impl IntoElement {
        let mut maximized = use_state(|| false);
        let mut picker_drag = use_state(|| PickerDrag::Idle);
        let window_id = Platform::window_id();

        use_side_effect(move || {
            let _ = Platform::get().current_window().root_size.read();
            Platform::get().with_window(window_id, move |window| {
                let is_maximized = window.is_maximized();
                if maximized
                    .try_peek()
                    .is_some_and(|current| *current != is_maximized)
                    && let Some(mut current) = maximized.try_write()
                {
                    *current = is_maximized;
                }
            });
        });

        if *self == Self::Compact {
            return rect()
                .width(Size::fill())
                .height(Size::px(35.))
                .child(CompactDragHandle);
        }

        let minimize = move |_| {
            Platform::get().with_window(window_id, |window| {
                window.set_minimized(true);
            });
        };

        let toggle_maximize = move |_| {
            Platform::get().with_window(window_id, |window| {
                window.set_maximized(!window.is_maximized());
            });
        };

        let close = move |_| {
            Platform::get().close_window(window_id);
        };

        rect()
            .window_drag()
            .width(Size::fill())
            .height(Size::px(28.))
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .padding(2.)
            .spacing(6.)
            .child(ControlButton {
                icon: lucide::x(),
                icon_size: 14.,
                on_press: close.into(),
            })
            .child(ControlButton {
                icon: lucide::minus(),
                icon_size: 14.,
                on_press: minimize.into(),
            })
            .child(ControlButton {
                icon: if maximized() {
                    lucide::copy()
                } else {
                    lucide::square()
                },
                icon_size: 12.,
                on_press: toggle_maximize.into(),
            })
            .maybe(*self == Self::WithDevicePicker, |el| {
                let on_pointer_down = move |event: Event<PointerEventData>| {
                    event.stop_propagation();
                    if event.button() == Some(MouseButton::Left) {
                        picker_drag.set(PickerDrag::Pressed(event.global_location()));
                    }
                };

                let on_capture_global_pointer_move = move |event: Event<PointerEventData>| {
                    let drag = *picker_drag.peek();
                    if let PickerDrag::Pressed(start) = drag
                        && start.distance_to(event.global_location()) > 5.
                    {
                        picker_drag.set(PickerDrag::Dragging);
                        Platform::get().with_window(window_id, |window| {
                            let _ = window.drag_window();
                        });
                    }
                };

                let on_capture_global_pointer_up = move |event: Event<PointerEventData>| {
                    if event.button() == Some(MouseButton::Left) {
                        if *picker_drag.peek() == PickerDrag::Dragging {
                            event.prevent_default();
                        }
                        picker_drag.set_if_modified(PickerDrag::Idle);
                    }
                };

                el.child(
                    rect()
                        .width(Size::flex(1.))
                        .on_pointer_down(on_pointer_down)
                        .on_capture_global_pointer_move(on_capture_global_pointer_move)
                        .on_capture_global_pointer_up(on_capture_global_pointer_up)
                        .child(DevicePicker::Titlebar),
                )
            })
    }
}

#[derive(PartialEq)]
struct ControlButton {
    icon: Bytes,
    icon_size: f32,
    on_press: EventHandler<Event<PressEventData>>,
}

impl Component for ControlButton {
    fn render(&self) -> impl IntoElement {
        let mut hovering = use_state(|| false);

        let on_pointer_enter = move |_| hovering.set_if_modified(true);

        let on_pointer_leave = move |_| hovering.set_if_modified(false);

        let on_pointer_down = |event: Event<PointerEventData>| event.stop_propagation();

        rect()
            .width(Size::px(24.))
            .height(Size::px(24.))
            .corner_radius(CornerRadius::new_all(12.))
            .background(Color::from_argb(
                if hovering() { 56 } else { 26 },
                255,
                255,
                255,
            ))
            .center()
            .on_pointer_enter(on_pointer_enter)
            .on_pointer_leave(on_pointer_leave)
            .on_pointer_down(on_pointer_down)
            .on_press(self.on_press.clone())
            .child(
                SvgViewer::new(self.icon.clone())
                    .width(Size::px(self.icon_size))
                    .height(Size::px(self.icon_size))
                    .stroke((238, 238, 238)),
            )
    }
}

#[derive(PartialEq)]
struct CompactDragHandle;

impl Component for CompactDragHandle {
    fn render(&self) -> impl IntoElement {
        let mut hovering = use_state(|| false);

        let on_pointer_enter = move |_| hovering.set_if_modified(true);

        let on_pointer_leave = move |_| hovering.set_if_modified(false);

        rect()
            .window_drag()
            .width(Size::flex(1.))
            .height(Size::px(31.))
            .corner_radius(CornerRadius::new_all(8.))
            .background(Color::from_argb(
                if hovering() { 56 } else { 26 },
                255,
                255,
                255,
            ))
            .center()
            .cursor(CursorIcon::Grab)
            .on_pointer_enter(on_pointer_enter)
            .on_pointer_leave(on_pointer_leave)
            .child(
                SvgViewer::new(lucide::grip_horizontal())
                    .width(Size::px(15.))
                    .height(Size::px(15.))
                    .stroke((190, 190, 190)),
            )
    }
}
