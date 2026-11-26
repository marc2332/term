use freya::icons::lucide;
use freya::prelude::*;
use rio_vt::event::{ProgressReport, ProgressState};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TerminalProgress {
    pub report: ProgressReport,
}

impl Component for TerminalProgress {
    fn render(&self) -> impl IntoElement {
        let theme = use_theme();
        let description = match (self.report.state, self.report.progress) {
            (ProgressState::Error, Some(progress)) => {
                format!("Terminal progress error: {progress}%")
            }
            (ProgressState::Error, None) => "Terminal progress error".into(),
            (ProgressState::Pause, Some(progress)) => {
                format!("Terminal progress paused: {progress}%")
            }
            (ProgressState::Pause, None) => "Terminal progress paused".into(),
            (ProgressState::Set, Some(progress)) => format!("Terminal progress: {progress}%"),
            _ => "Terminal working".into(),
        };
        let indicator: Element = match self.report.state {
            ProgressState::Error | ProgressState::Pause => {
                SvgViewer::new(if self.report.state == ProgressState::Error {
                    lucide::circle_alert()
                } else {
                    lucide::pause()
                })
                .width(Size::px(14.))
                .height(Size::px(14.))
                .stroke(if self.report.state == ProgressState::Error {
                    *theme.read().get_var::<Color>(ColorRole::Error.key())
                } else {
                    *theme.read().get_var::<Color>(ColorRole::Warning.key())
                })
                .a11y_role(AccessibilityRole::ProgressIndicator)
                .a11y_alt(description.clone())
                .into_element()
            }
            ProgressState::Set | ProgressState::Indeterminate => CircularLoader::new()
                .size(14.)
                .primary_color(*theme.read().get_var::<Color>(ColorRole::Primary.key()))
                .a11y_alt(description.clone())
                .into_element(),
            ProgressState::Remove => rect().into_element(),
        };
        rect()
            .width(Size::px(20.))
            .height(Size::px(20.))
            .center()
            .child(
                TooltipContainer::new(Tooltip::new_text(description))
                    .position(AttachedPosition::Top)
                    .child(indicator),
            )
    }
}
