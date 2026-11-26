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
                el.child(
                    Button::new()
                        .rounded_full()
                        .on_press(move |_| {
                            performance
                                .set_performance_visible(!performance.is_performance_visible());
                        })
                        .child("Toggle performance overlay"),
                )
                .child(
                    Button::new()
                        .rounded_full()
                        .on_press(move |_| metrics.set_stats_visible(!metrics.is_stats_visible()))
                        .child("Toggle stats overlay"),
                )
            })
    }
}
