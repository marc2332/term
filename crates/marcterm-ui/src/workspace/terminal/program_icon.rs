use freya::icons::lucide;
use freya::prelude::*;
use freya::terminal::TerminalHandle;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgramIcon {
    #[default]
    Generic,
    Claude,
    Pi,
    OpenCode,
}

impl ProgramIcon {
    pub fn from_title(title: &str) -> Self {
        let title = title.trim();
        if title.starts_with('✳') {
            return Self::Claude;
        }
        if title
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("oc |"))
        {
            return Self::OpenCode;
        }

        let program = title
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_end_matches(':');

        if program.eq_ignore_ascii_case("claude") {
            Self::Claude
        } else if program.eq_ignore_ascii_case("pi") || matches!(program, "π" | "Π") {
            Self::Pi
        } else if program.eq_ignore_ascii_case("opencode") {
            Self::OpenCode
        } else {
            Self::Generic
        }
    }

    pub fn from_terminal(handle: &TerminalHandle) -> Self {
        Self::from_title(&handle.term().title)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Generic => "Program",
            Self::Claude => "Claude Code",
            Self::Pi => "Pi Agent",
            Self::OpenCode => "OpenCode",
        }
    }
}

impl Component for ProgramIcon {
    fn render(&self) -> impl IntoElement {
        rect()
            .width(Size::px(16.))
            .height(Size::px(16.))
            .a11y_alt(self.name())
            .child(
                match self {
                    Self::Generic => SvgViewer::new(lucide::terminal()).stroke((170, 170, 182)),
                    Self::Claude => {
                        SvgViewer::new(include_bytes!("../../../assets/programs/claude.svg"))
                            .fill((217, 119, 87))
                    }
                    Self::Pi => SvgViewer::new(include_bytes!("../../../assets/programs/pi.svg")),
                    Self::OpenCode => {
                        SvgViewer::new(include_bytes!("../../../assets/programs/opencode.svg"))
                    }
                }
                .expanded(),
            )
    }
}
