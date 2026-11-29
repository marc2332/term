use freya::icons::lucide;
use freya::prelude::*;
use marcterm_ui::RoundedRippleExt;

#[derive(PartialEq)]
pub(super) struct TopBar {
    title: String,
    subtitle: Option<String>,
    back: Option<EventHandler<Event<PressEventData>>>,
    action: Option<Element>,
}

impl TopBar {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            back: None,
            action: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn back(mut self, on_press: impl Into<EventHandler<Event<PressEventData>>>) -> Self {
        self.back = Some(on_press.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_element());
        self
    }
}

impl Component for TopBar {
    fn render(&self) -> impl IntoElement {
        let theme = use_theme();
        let theme = theme.read();
        let surface = *theme.get_var::<Color>(ColorRole::SurfaceTertiary.key());
        let secondary = *theme.get_var::<Color>(ColorRole::TextSecondary.key());

        rect()
            .width(Size::fill())
            .height(Size::px(56.))
            .horizontal()
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .padding((0., 12.))
            .spacing(8.)
            .background(surface)
            .map(self.back.clone(), |el, on_press| {
                el.child(
                    Button::new()
                        .flat()
                        .rounded_full()
                        .width(Size::px(44.))
                        .height(Size::px(44.))
                        .padding(0.)
                        .on_press(on_press)
                        .rounded_ripple()
                        .child(
                            SvgViewer::new(lucide::arrow_left())
                                .width(Size::px(22.))
                                .height(Size::px(22.))
                                .theme_stroke()
                                .a11y_alt("Back"),
                        ),
                )
            })
            .child(
                rect()
                    .width(Size::flex(1.))
                    .child(
                        label()
                            .text(self.title.clone())
                            .subtitle()
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .map(self.subtitle.clone(), |el, subtitle| {
                        el.child(
                            label()
                                .text(subtitle)
                                .caption()
                                .color(secondary)
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis),
                        )
                    }),
            )
            .maybe_child(self.action.clone())
    }
}
