use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use marcterm_ui::{SettingsContent, SettingsSection};

#[derive(PartialEq)]
pub(crate) struct SettingsModal {
    pub open: State<bool>,
}

impl Component for SettingsModal {
    fn render(&self) -> impl IntoElement {
        let mut open = self.open;

        let on_close_request = move |_| open.set(false);

        Popup::new()
            .width(Size::px(720.))
            .height(Size::px(480.))
            .padding(0.)
            .max_width(Size::window_percent(94.))
            .max_height(Size::window_percent(90.))
            .on_close_request(on_close_request)
            .maybe(*open.read(), |el| {
                let on_press = move |_| open.set(false);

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
                                        .on_press(on_press)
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

#[derive(PartialEq)]
struct SettingsView;

impl Component for SettingsView {
    fn render(&self) -> impl IntoElement {
        let mut page = use_state(|| SettingsSection::Metrics);
        let popup_theme = get_theme!(&None, PopupThemePreference, "popup");

        let popup_radius = popup_theme.corner_radius;
        let sidebar_radius =
            CornerRadius::new(popup_radius.top_left(), 0., 0., popup_radius.bottom_left())
                .with_smoothing(popup_radius.smoothing());

        rect()
            .width(Size::fill())
            .height(Size::flex(1.))
            .horizontal()
            .content(Content::flex())
            .child(
                rect()
                    .a11y_alt("Settings navigation")
                    .width(Size::px(180.))
                    .height(Size::fill())
                    .padding((10., 8.))
                    .spacing(6.)
                    .theme_background()
                    .corner_radius(sidebar_radius)
                    .children(
                        [
                            (SettingsSection::Metrics, "Metrics", lucide::activity()),
                            (SettingsSection::About, "About", lucide::info()),
                        ]
                        .into_iter()
                        .map(|(target, title, icon)| {
                            let on_press = move |_| page.set_if_modified(target);

                            Activable::new(
                                SideBarItem::new().on_press(on_press).ripple().child(
                                    rect()
                                        .a11y_alt(title)
                                        .horizontal()
                                        .cross_align(Alignment::Center)
                                        .spacing(8.)
                                        .child(
                                            SvgViewer::new(icon)
                                                .a11y_alt(format!("{title} navigation icon"))
                                                .width(Size::px(16.))
                                                .height(Size::px(16.)),
                                        )
                                        .child(title),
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
                    .margin((32., 0., 0., 0.))
                    .child(
                        rect()
                            .width(Size::fill())
                            .padding((20., 24.))
                            .child(SettingsContent {
                                section: *page.read(),
                            }),
                    ),
            )
    }
}
