use freya::prelude::*;

use crate::config::Config;

#[derive(PartialEq)]
pub(crate) struct AboutView;

impl Component for AboutView {
    fn render(&self) -> impl IntoElement {
        let mut copied = use_state(|| false);
        let theme = use_theme();
        let theme = theme.read();

        rect()
            .width(Size::fill())
            .cross_align(Alignment::Center)
            .spacing(12.)
            .padding((16., 0.))
            .child(
                ImageViewer::new(("marcterm-icon", include_bytes!("../../../../../icon.png")))
                    .width(Size::px(128.))
                    .height(Size::px(128.)),
            )
            .child(label().text("marcterm").subtitle())
            .child(
                label()
                    .text(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .body()
                    .color(*theme.get_var::<Color>(ColorRole::TextSecondary.key())),
            )
            .child(
                rect()
                    .horizontal()
                    .spacing(16.)
                    .child(
                        Link::new("https://term.mespin.me").child(
                            label()
                                .text("Website")
                                .color(*theme.get_var::<Color>(ColorRole::Primary.key())),
                        ),
                    )
                    .child(
                        Link::new("https://github.com/marc2332/term").child(
                            label()
                                .text("Source code")
                                .color(*theme.get_var::<Color>(ColorRole::Primary.key())),
                        ),
                    ),
            )
            .child(
                Button::new()
                    .rounded_full()
                    .on_press(move |_| {
                        if let Ok(path) = Config::ensure_path() {
                            Clipboard::set_text_deferred(path.display().to_string());
                            copied.set(true);
                        }
                    })
                    .child(if *copied.read() {
                        "Copied!"
                    } else {
                        "Copy config path"
                    }),
            )
    }
}
