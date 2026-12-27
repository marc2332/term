use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::TabId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentIcon {
    Robot,
    Sparkles,
    Shield,
    Wrench,
    Compass,
    Brain,
    Bug,
    Code,
    Flask,
    Hammer,
    Terminal,
    Rocket,
    Zap,
    Search,
    Book,
    Pi,
    Claude,
    OpenCode,
}

impl AgentIcon {
    pub const ALL: [Self; 18] = [
        Self::Robot,
        Self::Sparkles,
        Self::Shield,
        Self::Wrench,
        Self::Compass,
        Self::Brain,
        Self::Bug,
        Self::Code,
        Self::Flask,
        Self::Hammer,
        Self::Terminal,
        Self::Rocket,
        Self::Zap,
        Self::Search,
        Self::Book,
        Self::Pi,
        Self::Claude,
        Self::OpenCode,
    ];

    pub const fn supports_color(self) -> bool {
        !matches!(self, Self::Pi | Self::Claude | Self::OpenCode)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentIconColor {
    Blue,
    Mint,
    Pink,
    Gold,
    Violet,
    Cyan,
    Coral,
    Lime,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentProfileSummary {
    pub id: TabId,
    pub name: String,
    pub icon: Option<AgentIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_color: Option<AgentIconColor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentProfileDraft {
    pub name: String,
    pub icon: Option<AgentIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_color: Option<AgentIconColor>,
    pub executable: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentProfileDefinition {
    pub id: TabId,
    pub revision: u64,
    #[serde(flatten)]
    pub draft: AgentProfileDraft,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct UpdateAgentProfile {
    pub revision: u64,
    #[serde(flatten)]
    pub draft: AgentProfileDraft,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentCatalog {
    pub profiles: Vec<AgentProfileSummary>,
}

impl AgentCatalog {
    pub fn profile(&self, id: TabId) -> Option<&AgentProfileSummary> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    pub fn profile_for_role(&self, role: AgentRole) -> Option<&AgentProfileSummary> {
        let mut matches = self
            .profiles
            .iter()
            .filter(|profile| profile.name.eq_ignore_ascii_case(role.name()));
        let profile = matches.next()?;
        matches.next().is_none().then_some(profile)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentActivity {
    Working,
    Stopped(TabId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRole {
    Builder,
    Researcher,
    Watcher,
    Reviewer,
}

impl AgentRole {
    pub fn name(self) -> &'static str {
        match self {
            Self::Builder => "Builder",
            Self::Researcher => "Researcher",
            Self::Watcher => "Watcher",
            Self::Reviewer => "Reviewer",
        }
    }

    pub fn icon(self) -> AgentIcon {
        match self {
            Self::Builder => AgentIcon::Wrench,
            Self::Researcher => AgentIcon::Flask,
            Self::Watcher => AgentIcon::Search,
            Self::Reviewer => AgentIcon::Bug,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentPanel {
    pub panel_id: TabId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<AgentProfileSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<AgentRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<AgentActivity>,
}

impl AgentPanel {
    pub fn is_profile_bot(&self) -> bool {
        self.profile.is_some()
    }

    pub fn display_title(&self) -> &str {
        self.display_title_with_catalog(None)
    }

    pub fn display_title_with_catalog<'a>(&'a self, catalog: Option<&'a AgentCatalog>) -> &'a str {
        self.title
            .as_deref()
            .or_else(|| {
                self.role.map(|role| {
                    catalog
                        .and_then(|catalog| catalog.profile_for_role(role))
                        .map_or_else(|| role.name(), |profile| profile.name.as_str())
                })
            })
            .or_else(|| self.profile.as_ref().map(|profile| profile.name.as_str()))
            .unwrap_or("Agent")
    }

    pub fn valid_title(title: &str) -> bool {
        !title.trim().is_empty()
            && title.chars().count() <= 72
            && !title.chars().any(|character| {
                character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')
            })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LaunchAgentRequest {
    pub target: AgentTarget,
    pub panel_id: TabId,
    pub profile_id: TabId,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentTarget {
    Standalone,
    WorktreeSplit {
        project: PathBuf,
        worktree: PathBuf,
        target_session_id: String,
        vertical: bool,
    },
}

impl AgentProfileDefinition {
    pub fn summary(&self) -> AgentProfileSummary {
        AgentProfileSummary {
            id: self.id,
            name: self.draft.name.clone(),
            icon: self.draft.icon,
            icon_color: self.draft.icon_color,
        }
    }
}
