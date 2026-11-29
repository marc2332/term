use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::router::RouterContext;
use freya_page::Page;
use marcterm_ui::WorkspaceRow;

use crate::shell::{routes::Route, top_bar::TopBar};

#[derive(PartialEq)]
pub(in crate::shell) struct Settings;

impl Component for Settings {
    fn render(&self) -> impl IntoElement {
        let links = rect().width(Size::fill()).spacing(4.).children(
            [
                (Route::Plugins, "Plugins", lucide::puzzle()),
                (Route::Metrics, "Metrics", lucide::activity()),
                (Route::About, "About", lucide::info()),
            ]
            .map(|(next, title, icon)| {
                let on_press = move |_| RouterContext::get().push(next.clone());

                Button::new()
                    .key(title)
                    .flat()
                    .width(Size::fill())
                    .height(Size::px(48.))
                    .on_press(on_press)
                    .ripple()
                    .child(
                        WorkspaceRow::new(
                            title,
                            SvgViewer::new(icon)
                                .width(Size::px(20.))
                                .height(Size::px(20.))
                                .theme_stroke(),
                        )
                        .trailing(
                            SvgViewer::new(lucide::chevron_right())
                                .width(Size::px(16.))
                                .height(Size::px(16.))
                                .theme_stroke(),
                        ),
                    )
            }),
        );

        Page::new(rect().width(Size::fill()).padding(12.).child(links))
            .scroll_body(true)
            .header(TopBar::new("Settings"))
    }
}
