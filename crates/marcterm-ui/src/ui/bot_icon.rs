use freya::icons::lucide;
use freya::prelude::*;
use marcterm_protocol::{AgentIcon, AgentIconColor, AgentProfileSummary};

use crate::ProgramIcon;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct BotIcon {
    icon: AgentIcon,
    color: Option<AgentIconColor>,
}

impl BotIcon {
    pub const COLORS: [(AgentIconColor, &str); 8] = [
        (AgentIconColor::Blue, "Blue"),
        (AgentIconColor::Mint, "Mint"),
        (AgentIconColor::Pink, "Pink"),
        (AgentIconColor::Gold, "Gold"),
        (AgentIconColor::Violet, "Violet"),
        (AgentIconColor::Cyan, "Cyan"),
        (AgentIconColor::Coral, "Coral"),
        (AgentIconColor::Lime, "Lime"),
    ];

    pub fn new(icon: AgentIcon, color: Option<AgentIconColor>) -> Self {
        let color = color.filter(|_| icon.supports_color());
        Self { icon, color }
    }

    pub fn for_profile(profile: &AgentProfileSummary) -> Option<Self> {
        profile.icon.map(|icon| Self::new(icon, profile.icon_color))
    }

    pub fn svg(self) -> SvgViewer {
        let symbol = |source, name| (SvgViewer::new(source), name);
        let program = |icon: ProgramIcon| (icon.svg(), icon.name());
        let (viewer, name) = match self.icon {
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
        viewer.a11y_alt(name).map(self.color, |viewer, color| {
            viewer.stroke(Self::stroke(color))
        })
    }

    pub fn stroke(color: AgentIconColor) -> Color {
        let (red, green, blue) = match color {
            AgentIconColor::Blue => (130, 171, 255),
            AgentIconColor::Mint => (82, 208, 169),
            AgentIconColor::Pink => (232, 147, 197),
            AgentIconColor::Gold => (243, 188, 108),
            AgentIconColor::Violet => (179, 153, 244),
            AgentIconColor::Cyan => (109, 204, 225),
            AgentIconColor::Coral => (241, 151, 132),
            AgentIconColor::Lime => (193, 212, 128),
        };
        Color::from_rgb(red, green, blue)
    }
}
