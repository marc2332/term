use std::rc::Rc;

use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use freya::terminal::TerminalId;

use crate::workspace::{RemotePhase, WorkspaceBackend};

#[derive(Clone, PartialEq)]
pub struct TerminalStatus {
    pub backend: Rc<WorkspaceBackend>,
    pub terminal_id: TerminalId,
    pub phase: RemotePhase,
}

impl ComponentOwned for TerminalStatus {
    fn render(self) -> impl IntoElement {
        let theme = use_theme();
        let theme = theme.read();
        let warning = *theme.get_var::<Color>(ColorRole::Warning.key());
        rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::wrap_spacing(4.))
            .cross_align(Alignment::Center)
            .spacing(6.)
            .padding(*theme.get_var::<Gaps>(PaddingRole::TIGHT.key()))
            .corner_radius(6.)
            .theme_color()
            .map(self.phase.notice(), |el, message| {
                el.child(
                    rect()
                        .max_width(Size::fill())
                        .horizontal()
                        .cross_align(Alignment::Center)
                        .main_align(Alignment::Center)
                        .spacing(6.)
                        .maybe(self.phase == RemotePhase::Observing, |el| {
                            el.child(
                                SvgViewer::new(lucide::eye())
                                    .width(Size::px(14.))
                                    .height(Size::px(14.))
                                    .stroke(warning)
                                    .a11y_alt("Read-only mode"),
                            )
                        })
                        .child(
                            label()
                                .text(message.to_owned())
                                .caption()
                                .max_width(Size::fill())
                                .max_lines(2),
                        ),
                )
            })
            .maybe(self.phase == RemotePhase::Observing, |el| {
                el.child(
                    Button::new()
                        .flat()
                        .compact()
                        .focusable(false)
                        .on_press(move |event: Event<PressEventData>| {
                            event.stop_propagation();
                            self.backend.take_control(self.terminal_id);
                        })
                        .ripple()
                        .child("Take control"),
                )
            })
    }
}
