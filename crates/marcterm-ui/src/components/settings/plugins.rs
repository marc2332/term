use freya::icons::lucide;
use freya::prelude::*;
use marcterm_client::Connection;

#[derive(PartialEq, Clone)]
pub(crate) struct PluginsView {
    pub connection: Connection,
}

impl Component for PluginsView {
    fn render(&self) -> impl IntoElement {
        let connection = self.connection.clone();
        let mut plugins = use_future(move || {
            let connection = connection.clone();
            async move { connection.plugins().await }
        });
        let theme = use_theme();
        let theme = theme.read();

        rect()
            .width(Size::fill())
            .spacing(12.)
            .child(label().text("Plugins").subtitle())
            .child(
                label()
                    .text("Plugins loaded by the connected server.")
                    .body()
                    .color(*theme.get_var::<Color>(ColorRole::TextSecondary.key()))
                    .max_lines(3),
            )
            .child(match &*plugins.state().read() {
                FutureState::Pending | FutureState::Loading => rect()
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .spacing(8.)
                    .child(CircularLoader::new())
                    .child("Loading plugins…")
                    .into_element(),
                FutureState::Fulfilled(Err(error)) => {
                    let on_press = move |_| plugins.start();

                    rect()
                        .spacing(12.)
                        .child(
                            label()
                                .text(format!("Unable to load plugins: {error}"))
                                .max_lines(5)
                                .color(*theme.get_var::<Color>(ColorRole::Error.key())),
                        )
                        .child(Button::new().on_press(on_press).child("Retry"))
                        .into_element()
                }
                FutureState::Fulfilled(Ok(plugins)) => rect()
                    .width(Size::fill())
                    .spacing(10.)
                    .maybe(plugins.is_empty(), |el| {
                        el.child("This server has no plugins loaded.")
                    })
                    .children(plugins.iter().map(|plugin| {
                        rect()
                            .key(&plugin.id)
                            .width(Size::fill())
                            .a11y_alt(format!("Plugin {}", plugin.id))
                            .content(Content::flex())
                            .padding(*theme.get_var::<Gaps>(PaddingRole::RELAXED.key()))
                            .corner_radius(
                                *theme.get_var::<CornerRadius>(CornerRadiusRole::Lg.key()),
                            )
                            .background(*theme.get_var::<Color>(ColorRole::SurfacePrimary.key()))
                            .border(
                                Border::new()
                                    .width(1.)
                                    .fill(*theme.get_var::<Color>(ColorRole::Border.key())),
                            )
                            .horizontal()
                            .cross_align(Alignment::Center)
                            .spacing(12.)
                            .child(
                                rect()
                                    .a11y_alt(format!("Icon for plugin {}", plugin.id))
                                    .width(Size::px(22.))
                                    .height(Size::px(22.))
                                    .child(
                                        SvgViewer::new(lucide::puzzle())
                                            .width(Size::px(22.))
                                            .height(Size::px(22.))
                                            .stroke(
                                                *theme.get_var::<Color>(ColorRole::Primary.key()),
                                            ),
                                    ),
                            )
                            .child(
                                label()
                                    .text(plugin.id.clone())
                                    .width(Size::flex(1.))
                                    .max_lines(1),
                            )
                    }))
                    .into_element(),
            })
    }
}
