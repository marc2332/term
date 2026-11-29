use freya::icons::lucide;
use freya::prelude::*;
use freya::router::RouterContext;
use freya_page::Page;
use marcterm_ui::workspace::BackendContext;
use marcterm_ui::{RoundedRippleExt, SettingsContent, SettingsSection, WorkspaceRow};

use crate::shell::{routes::Route, top_bar::TopBar};

#[derive(PartialEq)]
pub(super) struct Settings;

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
                    .rounded_ripple()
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

#[derive(PartialEq)]
pub(super) struct Plugins;

impl Component for Plugins {
    fn render(&self) -> impl IntoElement {
        SettingsDetail(SettingsSection::Plugins)
    }
}

#[derive(PartialEq)]
pub(super) struct Metrics;

impl Component for Metrics {
    fn render(&self) -> impl IntoElement {
        SettingsDetail(SettingsSection::Metrics)
    }
}

#[derive(PartialEq)]
pub(super) struct About;

impl Component for About {
    fn render(&self) -> impl IntoElement {
        SettingsDetail(SettingsSection::About)
    }
}

#[derive(PartialEq)]
struct SettingsDetail(SettingsSection);

impl Component for SettingsDetail {
    fn render(&self) -> impl IntoElement {
        let backend = use_hook(BackendContext::get);
        let title = match self.0 {
            SettingsSection::Plugins => "Plugins",
            SettingsSection::Metrics => "Metrics",
            SettingsSection::About => "About",
        };

        Page::new(
            rect()
                .width(Size::fill())
                .padding(12.)
                .child(SettingsContent {
                    section: self.0,
                    connection: backend.map(|backend| backend.0.connection.clone()),
                }),
        )
        .scroll_body(true)
        .header(TopBar::new(title).back(|_| RouterContext::get().go_back()))
    }
}
