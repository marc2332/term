use freya::{animation::*, prelude::*};
use freya_gestures::{SwipeAxis, SwipeTracker};

#[derive(Clone, PartialEq)]
pub struct SnapReveal {
    pub open: State<bool>,
    pub label: &'static str,
    pub header: Element,
    pub header_scroll: Option<ScrollController>,
    pub header_height: f32,
    pub front: Element,
    pub behind: Element,
}

#[derive(Clone, PartialEq)]
struct Drag {
    swipe: SwipeTracker,
    scroll_origin: f64,
    start_offset: f32,
}

impl ComponentOwned for SnapReveal {
    fn render(self) -> impl IntoElement {
        let mut open = self.open;
        let theme = use_theme();
        let grip = use_a11y();
        let focus = use_focus(grip);
        let mut travel = use_state(|| 0_f32);
        let mut drag = use_state(|| Drag {
            swipe: SwipeTracker::new(6.),
            scroll_origin: 0.,
            start_offset: 0.,
        });
        let mut offset = use_state(|| 0_f32);
        let mut release = use_state(|| 0_usize);
        let destination = if *open.read() { *travel.read() } else { 0. };
        let animation = use_animation_with_dependencies(
            &(destination, *release.read()),
            move |config, &(destination, _)| {
                config.on_change(OnChange::Rerun);
                AnimNum::new(*offset.peek(), destination)
                    .time(180)
                    .function(Function::Cubic)
                    .ease(Ease::Out)
            },
        );
        use_side_effect(move || {
            let position = animation.get().value();
            if !drag.peek().swipe.is_active() {
                offset.set_if_modified(position);
            }
        });

        let header_height = self.header_height;
        let header_scroll = self.header_scroll;

        let on_press = move |_| {
            grip.request_focus();
            offset.set_if_modified(animation.peek().value());
            open.toggle();
        };

        let on_pointer_down = move |event: Event<PointerEventData>| {
            let mut active = drag.peek().clone();
            if active.swipe.begin(&event) {
                active.scroll_origin = header_scroll.map_or(0., |scroll| scroll.position().x);
                active.start_offset = animation.peek().value();
                offset.set_if_modified(active.start_offset);
                drag.set(active);
            }
        };

        let on_capture_global_pointer_move = move |event: Event<PointerEventData>| {
            let mut active = drag.peek().clone();
            let Some(movement) = active.swipe.update(&event) else {
                return;
            };

            match movement.axis {
                Some(SwipeAxis::Vertical) => offset.set_if_modified(
                    (active.start_offset + movement.dy as f32).clamp(0., *travel.peek()),
                ),
                Some(SwipeAxis::Horizontal) => {
                    if matches!(&*event, PointerEventData::Touch(_))
                        && let Some(mut scroll) = header_scroll
                    {
                        scroll.scroll_to_x(active.scroll_origin - movement.dx);
                    }
                }
                None => {}
            }
            drag.set_if_modified(active);
        };

        let on_capture_global_pointer_up = move |event: Event<PointerEventData>| {
            let mut active = drag.peek().clone();
            let Some((movement, elapsed)) = active.swipe.release(&event) else {
                return;
            };
            let start_offset = active.start_offset;
            drag.set(active);

            if movement.axis.is_some() {
                event.prevent_default();
            }
            if movement.axis != Some(SwipeAxis::Vertical) {
                return;
            }

            let distance = movement.dy as f32;
            let next = if distance.abs() > 32. && distance.abs() / elapsed.as_secs_f32() > 850. {
                distance > 0.
            } else {
                start_offset + distance > *travel.peek() / 2.
            };
            open.set_if_modified(next);
            *release.write() += 1;
        };

        let on_touch_cancel = move |event: Event<TouchEventData>| {
            let mut active = drag.peek().clone();
            if active.swipe.cancel(&event) {
                drag.set(active);
                *release.write() += 1;
            }
        };

        let on_sized = move |event: Event<SizedEventData>| {
            travel.set_if_modified((event.area.height() - header_height).max(0.));
        };

        let position = if drag.read().swipe.is_active() {
            *offset.read()
        } else {
            animation.get().value()
        };
        let distance = *travel.read();
        let opacity = if distance > 0. {
            (1. - position / distance).clamp(0., 1.)
        } else {
            1.
        };
        let theme = theme.read();
        let background = theme
            .get_var::<Color>(ColorRole::Background.key())
            .with_af32(opacity);
        let focus_border = *theme.get_var::<Color>(ColorRole::BorderFocus.key());

        rect()
            .expanded()
            .overflow(Overflow::Clip)
            .on_capture_global_pointer_move(on_capture_global_pointer_move)
            .on_capture_global_pointer_up(on_capture_global_pointer_up)
            .on_touch_cancel(on_touch_cancel)
            .on_sized(on_sized)
            .child(
                rect()
                    .position(Position::new_absolute().top(0.).left(0.))
                    .width(Size::fill())
                    .height(Size::px(position.clamp(0., distance)))
                    .overflow(Overflow::Clip)
                    .maybe(position > 0., |el| {
                        el.child(
                            rect()
                                .width(Size::fill())
                                .height(Size::px(distance))
                                .child(self.behind),
                        )
                    }),
            )
            .child(
                rect()
                    .expanded()
                    .position(Position::new_absolute().top(position).left(0.))
                    .content(Content::flex())
                    .background(background)
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::px(header_height))
                            .cross_align(Alignment::Center)
                            .a11y_id(grip)
                            .a11y_focusable(true)
                            .a11y_alt(self.label)
                            .a11y_role(AccessibilityRole::Button)
                            .on_press(on_press)
                            .on_pointer_down(on_pointer_down)
                            .maybe(focus() == Focus::Keyboard, |el| {
                                el.border(Border::new().fill(focus_border).width(2.))
                            })
                            .child(self.header),
                    )
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::flex(1.))
                            .child(self.front),
                    ),
            )
    }
}
