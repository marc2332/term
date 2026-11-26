use freya::icons::lucide;
use freya::material_design::SideBarItemRippleExt;
use freya::prelude::*;
use freya::radio::*;

use crate::MobileLayout;
use crate::components::settings::about::AboutView;
use crate::components::settings::metrics::MetricsView;
use crate::components::settings::plugins::PluginsView;
use crate::state::AppChannel;
use crate::workspace::BackendContext;

mod about;
mod metrics;
mod plugins;

#[derive(PartialEq)]
pub(crate) struct SettingsModal {
    pub show: bool,
}

impl Component for SettingsModal {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);

        Popup::new()
            .width(Size::px(720.))
            .height(Size::px(480.))
            .padding(0.)
            .max_width(Size::window_percent(94.))
            .max_height(Size::window_percent(90.))
            .on_close_request(move |_| radio.write().close_modal())
            .maybe(self.show, |el| {
                el.child(
                    rect()
                        .expanded()
                        .content(Content::flex())
                        .child(SettingsView)
                        .child(
                            rect()
                                .position(Position::new_absolute().top(8.).right(8.))
                                .layer(Layer::Relative(1))
                                .width(Size::px(30.))
                                .height(Size::px(30.))
                                .child(
                                    Button::new()
                                        .flat()
                                        .rounded_full()
                                        .padding(0.)
                                        .width(Size::px(30.))
                                        .height(Size::px(30.))
                                        .on_press(move |_| radio.write().close_modal())
                                        .child(
                                            rect()
                                                .a11y_alt("Close settings")
                                                .width(Size::px(16.))
                                                .height(Size::px(16.))
                                                .child(
                                                    SvgViewer::new(lucide::x())
                                                        .width(Size::px(16.))
                                                        .height(Size::px(16.)),
                                                ),
                                        ),
                                ),
                        ),
                )
            })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SettingsPage {
    Plugins,
    Metrics,
    About,
}

#[derive(PartialEq)]
struct SettingsView;

impl Component for SettingsView {
    fn render(&self) -> impl IntoElement {
        let mut page = use_state(|| SettingsPage::Plugins);
        let mobile = use_hook(MobileLayout::get).0;
        let backend = use_hook(BackendContext::get).map(|context| context.0);
        let connected = backend.is_some();

        rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .margin((32., 0., 0., 0.))
            .horizontal()
            .content(Content::flex())
            .child(
                rect()
                    .a11y_alt("Settings navigation")
                    .width(Size::px(if mobile { 76. } else { 180. }))
                    .height(Size::fill())
                    .padding((10., 8.))
                    .spacing(6.)
                    .children(
                        [
                            (SettingsPage::Plugins, "Plugins", lucide::puzzle()),
                            (SettingsPage::Metrics, "Metrics", lucide::activity()),
                            (SettingsPage::About, "About", lucide::info()),
                        ]
                        .into_iter()
                        .map(|(target, title, icon)| {
                            Activable::new(
                                SideBarItem::new()
                                    .on_press(move |_| page.set_if_modified(target))
                                    .ripple()
                                    .child(
                                        rect()
                                            .a11y_alt(title)
                                            .horizontal()
                                            .cross_align(Alignment::Center)
                                            .maybe(mobile, |el| {
                                                el.width(Size::fill())
                                                    .height(Size::px(24.))
                                                    .center()
                                            })
                                            .spacing(8.)
                                            .child(
                                                SvgViewer::new(icon)
                                                    .a11y_alt(format!("{title} navigation icon"))
                                                    .width(Size::px(16.))
                                                    .height(Size::px(16.)),
                                            )
                                            .maybe(!mobile, |el| el.child(title)),
                                    ),
                            )
                            .key(title)
                            .active(*page.read() == target)
                        }),
                    ),
            )
            .child(
                ScrollView::new()
                    .width(Size::flex(1.))
                    .height(Size::fill())
                    .child(
                        rect()
                            .width(Size::fill())
                            .padding((20., 24.))
                            .maybe(*page.read() == SettingsPage::Plugins, |el| {
                                el.map(backend, |el, backend| {
                                    el.child(
                                        rect()
                                            .width(Size::fill())
                                            .key(backend.connection.server_id().to_owned())
                                            .child(PluginsView {
                                                connection: backend.connection.clone(),
                                            }),
                                    )
                                })
                                .maybe_child(
                                    (!connected)
                                        .then_some("Connect to a server to see its plugins."),
                                )
                            })
                            .maybe(*page.read() == SettingsPage::Metrics, |el| {
                                el.child(MetricsView)
                            })
                            .maybe(*page.read() == SettingsPage::About, |el| {
                                el.child(AboutView)
                            }),
                    ),
            )
    }
}
