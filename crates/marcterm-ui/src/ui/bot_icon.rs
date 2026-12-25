use freya::icons::lucide;
use freya::prelude::*;
use marcterm_protocol::AgentIcon;

use crate::ProgramIcon;

pub struct BotIcon(pub AgentIcon);

impl BotIcon {
    pub fn svg(self) -> SvgViewer {
        let symbol = |source, name| (SvgViewer::new(source), name);
        let program = |icon: ProgramIcon| (icon.svg(), icon.name());
        let (viewer, name) = match self.0 {
            AgentIcon::Robot => symbol(lucide::bot(), "Robot"),
            AgentIcon::Sparkles => symbol(lucide::sparkles(), "Sparkles"),
            AgentIcon::Shield => symbol(lucide::shield(), "Shield"),
            AgentIcon::Wrench => symbol(lucide::wrench(), "Wrench"),
            AgentIcon::Compass => symbol(lucide::compass(), "Compass"),
            AgentIcon::Brain => symbol(lucide::brain(), "Brain"),
            AgentIcon::Bug => symbol(lucide::bug(), "Bug"),
            AgentIcon::Code => symbol(lucide::code(), "Code"),
            AgentIcon::Flask => symbol(lucide::flask_conical(), "Flask"),
            AgentIcon::Hammer => symbol(lucide::hammer(), "Hammer"),
            AgentIcon::Terminal => symbol(lucide::terminal(), "Terminal"),
            AgentIcon::Rocket => symbol(lucide::rocket(), "Rocket"),
            AgentIcon::Zap => symbol(lucide::zap(), "Lightning"),
            AgentIcon::Search => symbol(lucide::search(), "Search"),
            AgentIcon::Book => symbol(lucide::book_open(), "Book"),
            AgentIcon::Pi => program(ProgramIcon::Pi),
            AgentIcon::Claude => program(ProgramIcon::Claude),
            AgentIcon::OpenCode => program(ProgramIcon::OpenCode),
        };
        viewer.a11y_alt(name)
    }
}
