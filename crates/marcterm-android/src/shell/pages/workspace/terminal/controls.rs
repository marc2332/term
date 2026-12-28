use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::radio::*;
use freya::terminal::TerminalHandle;

use marcterm_ui::TerminalStatus;
use marcterm_ui::state::AppChannel;
use marcterm_ui::workspace::RemotePhase;

#[derive(Clone, PartialEq)]
pub(super) struct TerminalControls {
    pub handle: TerminalHandle,
}

impl Component for TerminalControls {
    fn render(&self) -> impl IntoElement {
        let radio = use_radio(AppChannel::Tabs);
        let id = self.handle.id();
        let backend = radio.read().backend.clone();
        let phase = backend
            .as_ref()
            .and_then(|backend| backend.phases.read().get(&id).cloned());
        let preserved = backend
            .as_ref()
            .is_some_and(|backend| backend.preserved.read().contains(&id));
        let ready = backend.is_none() || phase.as_ref() == Some(&RemotePhase::Ready);
        rect()
            .width(Size::fill())
            .height(Size::auto())
            .padding((4., 8.))
            .vertical()
            .spacing(4.)
            .maybe_child(
                backend
                    .as_ref()
                    .zip(phase.as_ref())
                    .filter(|(_, phase)| {
                        **phase != RemotePhase::Connecting && phase.notice().is_some()
                    })
                    .map(|(backend, phase)| TerminalStatus {
                        backend: backend.clone(),
                        terminal_id: id,
                        phase: phase.clone(),
                    }),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(38.))
                    .horizontal()
                    .content(Content::flex())
                    .spacing(2.)
                    .maybe_child(backend.map(|backend| {
                        let on_press = move |_| backend.toggle_preserve(id);

                        Self::button()
                            .width(Size::flex(1.7))
                            .on_press(on_press)
                            .ripple()
                            .child(if preserved { "Preserve" } else { "Fit" })
                    }))
                    .children(
                        [
                            ("Esc", b"\x1b".as_slice(), None),
                            ("Tab", b"\t".as_slice(), None),
                            ("Ctrl-C", b"\x03".as_slice(), None),
                            ("Up", b"\x1b[A".as_slice(), Some(lucide::arrow_up())),
                            ("Down", b"\x1b[B".as_slice(), Some(lucide::arrow_down())),
                            ("Left", b"\x1b[D".as_slice(), Some(lucide::arrow_left())),
                            ("Right", b"\x1b[C".as_slice(), Some(lucide::arrow_right())),
                        ]
                        .into_iter()
                        .map(|(title, bytes, icon)| {
                            let handle = self.handle.clone();
                            let on_press = move |_| {
                                if ready {
                                    let _ = handle.write(bytes);
                                }
                            };

                            Self::button()
                                .width(Size::flex(1.))
                                .on_press(on_press)
                                .ripple()
                                .child(match icon {
                                    Some(icon) => SvgViewer::new(icon)
                                        .a11y_alt(title)
                                        .width(Size::px(18.))
                                        .height(Size::px(18.))
                                        .theme_stroke()
                                        .into_element(),
                                    None => title.into(),
                                })
                        }),
                    ),
            )
    }
}

impl TerminalControls {
    fn button() -> Button {
        Button::new()
            .flat()
            .rounded_full()
            .height(Size::fill())
            .padding((0., 2.))
            .a11y_focusable(false)
    }
}
