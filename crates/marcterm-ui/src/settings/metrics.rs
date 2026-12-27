use freya::prelude::*;
use freya_metrics_plugin::MetricsContext;

#[derive(PartialEq)]
pub(crate) struct MetricsView;

impl Component for MetricsView {
    fn render(&self) -> impl IntoElement {
        let metrics = use_hook(MetricsContext::try_get);

        rect()
            .width(Size::fill())
            .spacing(12.)
            .maybe_child(
                metrics
                    .is_none()
                    .then_some("Metrics overlays are unavailable."),
            )
            .map(metrics, |el, metrics| {
                let performance = metrics.clone();
                let on_toggle_stats =
                    move |_| metrics.set_stats_visible(!metrics.is_stats_visible());

                let on_toggle_performance = move |_| {
                    performance.set_performance_visible(!performance.is_performance_visible());
                };

                el.child(
                    Button::new()
                        .rounded_full()
                        .on_press(on_toggle_performance)
                        .child("Toggle performance overlay"),
                )
                .child(
                    Button::new()
                        .rounded_full()
                        .on_press(on_toggle_stats)
                        .child("Toggle stats overlay"),
                )
            })
    }
}
