use std::time::Instant;

use freya::{animation::*, prelude::*};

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

#[derive(Clone, Copy)]
struct Drag {
    scroll_origin: f64,
    start_x: f32,
    start_y: f32,
    vertical: Option<bool>,
    start_offset: f32,
    started: Instant,
    finger: Option<u64>,
}

impl Drag {
    fn finger(event: &PointerEventData) -> Option<u64> {
        match event {
            PointerEventData::Touch(touch) => Some(touch.finger_id),
            PointerEventData::Mouse(_) => None,
        }
    }
}

impl Component for SnapReveal {
    fn render(&self) -> impl IntoElement {
        let mut open = self.open;
        let mut travel = use_state(|| 0_f32);
        let mut drag = use_state(|| None::<Drag>);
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
        let position = if drag.read().is_some() {
            *offset.read()
        } else {
            let position = animation.get().value();
            offset.set_if_modified(position);
            position
        };
        let distance = *travel.read();
        let opacity = if distance > 0. {
            (1. - position / distance).clamp(0., 1.)
        } else {
            1.
        };
        let background = use_theme()
            .read()
            .get_var::<Color>(ColorRole::Background.key())
            .with_af32(opacity);
        let grip = use_a11y();

        let header_height = self.header_height;
        let header_scroll = self.header_scroll;
        let handle = rect().width(Size::fill()).height(Size::px(header_height)).cross_align(Alignment::Center)
                    .a11y_id(grip).a11y_focusable(true).a11y_alt(self.label).a11y_role(AccessibilityRole::Button)
                    .on_press(move |_| {
                        let next = !*open.peek();
                        open.set(next);
                    })
                    .on_pointer_down(move |event: Event<PointerEventData>| {
                        if drag.peek().is_some_and(|active| active.finger != Drag::finger(&event)) || matches!(&*event, PointerEventData::Mouse(mouse) if mouse.button != Some(MouseButton::Left)) { return; }
                        drag.set(Some(Drag { scroll_origin: header_scroll.map_or(0., |scroll| scroll.position().x), start_x: event.global_location().x as f32, vertical: None, start_y: event.global_location().y as f32, start_offset: *offset.peek(), started: Instant::now(), finger: Drag::finger(&event) }));
                    })
                    .child(self.header.clone());

        rect()
            .expanded()
            .overflow(Overflow::Clip)
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let Some(mut active) = *drag.peek() else {
                    return;
                };
                if active.finger != Drag::finger(&event) {
                    return;
                }
                let horizontal = (event.global_location().x as f32 - active.start_x).abs();
                let distance = event.global_location().y as f32 - active.start_y;
                if active.vertical.is_none() && horizontal.max(distance.abs()) >= 6. {
                    active.vertical = Some(distance.abs() > horizontal);
                    drag.set(Some(active));
                }
                if active.vertical == Some(true) {
                    offset.set_if_modified(
                        (active.start_offset + distance).clamp(0., *travel.peek()),
                    );
                } else if active.vertical == Some(false)
                    && active.finger.is_some()
                    && let Some(mut scroll) = header_scroll
                {
                    scroll.scroll_to_x(
                        active.scroll_origin + f64::from(active.start_x)
                            - event.global_location().x,
                    );
                }
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                let Some(active) = *drag.peek() else { return };
                if active.finger != Drag::finger(&event) {
                    return;
                }
                if active.vertical.is_some() {
                    event.prevent_default();
                }
                drag.set(None);
                if active.vertical != Some(true) {
                    return;
                }
                let distance = event.global_location().y as f32 - active.start_y;
                let next = if distance.abs() > 32.
                    && distance.abs() / active.started.elapsed().as_secs_f32() > 850.
                {
                    distance > 0.
                } else {
                    active.start_offset + distance > *travel.peek() / 2.
                };
                open.set_if_modified(next);
                *release.write() += 1;
            })
            .on_touch_cancel(move |event: Event<TouchEventData>| {
                if drag
                    .peek()
                    .is_some_and(|active| active.finger == Some(event.finger_id))
                {
                    drag.set(None);
                    *release.write() += 1;
                }
            })
            .on_sized(move |event: Event<SizedEventData>| {
                travel.set_if_modified((event.area.height() - header_height).max(0.));
            })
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
                                .child(self.behind.clone()),
                        )
                    }),
            )
            .child(
                rect()
                    .expanded()
                    .position(Position::new_absolute().top(position).left(0.))
                    .content(Content::flex())
                    .background(background)
                    .child(handle)
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::flex(1.))
                            .child(self.front.clone()),
                    ),
            )
    }
}
