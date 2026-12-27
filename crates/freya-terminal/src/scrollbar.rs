use std::time::Duration;

use freya_components::scrollviews::{
    Axis, ScrollBar, ScrollBarContext, ScrollBarThumbEvents, ScrollPoint, ScrollSize,
    use_scroll_controller,
};
use freya_core::prelude::*;
use freya_sdk::timeout::use_timeout;
use torin::prelude::{Alignment, Area, Position, Size};

use crate::handle::{Scrollback, TerminalHandle};

// Freya adds a three-pixel inset at each end of the track.
const TRACK_INSET: f64 = 3.;

#[derive(PartialEq)]
pub(crate) struct TerminalScrollbar(pub(crate) TerminalHandle);

impl Component for TerminalScrollbar {
    fn render(&self) -> impl IntoElement {
        let handle = &self.0;
        let mut scrollback = use_state(|| handle.scrollback());
        let mut area = use_state(Area::zero);
        let mut clicking = use_state(|| None::<(Axis, f64)>);
        let controller = use_scroll_controller(Default::default);
        let timeout = use_timeout(|| Duration::from_secs(1));
        use_future({
            let handle = handle.clone();
            move || {
                let handle = handle.clone();
                async move {
                    loop {
                        let changed = handle.scrollback_changed.notified();
                        scrollback.set_if_modified(handle.scrollback());
                        changed.await;
                    }
                }
            }
        });

        let on_sized = move |event: Event<SizedEventData>| area.set_if_modified(event.area);
        let stop_mouse_down = |event: Event<MouseEventData>| event.stop_propagation();
        let on_thumb_down = move |event: Event<PointerEventData>| {
            if event.is_primary() {
                clicking.set(Some((Axis::Y, event.element_location().y)));
                event.prevent_default();
                event.stop_propagation();
            }
        };
        let on_thumb_press = move |event: Event<PointerEventData>| {
            clicking.set_if_modified(None);
            event.prevent_default();
            event.stop_propagation();
        };
        let on_pointer_move = {
            let handle = handle.clone();
            move |event: Event<PointerEventData>| {
                let Some((_, grab_offset)) = *clicking.peek() else {
                    return;
                };
                let area = *area.peek();
                if let Some(track) = Track::new(handle.scrollback(), area.height()) {
                    let thumb_top = event.global_location().y - area.min_y() as f64 - grab_offset;
                    handle.set_scrollback_offset(track.scrollback_offset(thumb_top));
                }
                event.prevent_default();
            }
        };
        let on_pointer_up = move |event: Event<PointerEventData>| {
            if clicking.peek().is_some() && event.is_primary() {
                clicking.set(None);
                event.prevent_default();
            }
        };
        let on_touch_cancel = move |_: Event<TouchEventData>| clicking.set_if_modified(None);

        let area = *area.read();
        let track = Track::new(*scrollback.read(), area.height());

        rect()
            .position(Position::new_absolute().top(0.).right(0.))
            .width(Size::px(if track.is_some() { 20. } else { 0. }))
            .height(Size::fill())
            .on_sized(on_sized)
            .on_capture_global_pointer_move(on_pointer_move)
            .on_capture_global_pointer_up(on_pointer_up)
            .on_touch_cancel(on_touch_cancel)
            .map(track, |anchor, track| {
                anchor
                    .a11y_role(AccessibilityRole::ScrollBar)
                    .a11y_alt("Terminal scrollback")
                    .on_mouse_down(stop_mouse_down)
                    .cross_align(Alignment::End)
                    .child(
                        rect()
                            .width(Size::px(0.))
                            .child(ScrollBar::new(ScrollBarContext {
                                axis: Axis::Y,
                                scroll_position: ScrollPoint::new(0., track.position),
                                viewport_size: ScrollSize::new(0., track.viewport_height),
                                content_size: ScrollSize::new(0., track.content_height),
                                scroll_controller: controller,
                                timeout,
                                auto_hide_scrollbars: false,
                                clicking_scrollbar: clicking,
                                thumb_events: ScrollBarThumbEvents {
                                    on_pointer_down: on_thumb_down.into(),
                                    on_pointer_press: on_thumb_press.into(),
                                },
                                thumb_offset: track.thumb_offset(),
                                track_size: Size::px(area.height()),
                                thumb_length: track.thumb_height as f32,
                            })),
                    )
            })
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::U64(self.0.id().0 as u64)
    }
}

struct Track {
    viewport_height: f64,
    content_height: f64,
    thumb_height: f64,
    position: f64,
    history: usize,
}

impl Track {
    fn new(scrollback: Scrollback, viewport_height: f32) -> Option<Self> {
        let viewport_height = f64::from(viewport_height);
        let track_height = viewport_height - 2. * TRACK_INSET;
        if scrollback.history == 0 || scrollback.rows == 0 || track_height <= 12. {
            return None;
        }

        let row_height = viewport_height / scrollback.rows as f64;
        let content_height = viewport_height + scrollback.history as f64 * row_height;
        let thumb_height =
            (track_height * viewport_height / content_height).clamp(12., track_height - 1.);
        Some(Self {
            viewport_height,
            content_height,
            thumb_height,
            position: (scrollback.history - scrollback.offset) as f64 * row_height,
            history: scrollback.history,
        })
    }

    fn thumb_travel(&self) -> f64 {
        self.viewport_height - 2. * TRACK_INSET - self.thumb_height
    }

    fn thumb_offset(&self) -> f32 {
        (self.position / (self.content_height - self.viewport_height) * self.thumb_travel()) as f32
    }

    fn scrollback_offset(&self, thumb_top: f64) -> usize {
        let progress = ((thumb_top - TRACK_INSET) / self.thumb_travel()).clamp(0., 1.);
        ((1. - progress) * self.history as f64).round() as usize
    }
}
