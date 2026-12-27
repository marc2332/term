use std::collections::{HashMap, HashSet};

use freya::prelude::spawn_in_window;
use marcterm_protocol::{
    AgentActivity, AgentCatalog, AgentProfileDefinition, AgentTarget, LaunchAgentRequest, TabId,
};

use crate::workspace::state::{AppChannel, AppRadio, AppStation};

#[derive(Clone, PartialEq)]
pub enum BotRun {
    Pending(TabId),
    Unknown(TabId),
    Failed(String),
}

impl BotRun {
    pub fn panel(&self) -> Option<TabId> {
        match self {
            Self::Pending(panel) | Self::Unknown(panel) => Some(*panel),
            Self::Failed(_) => None,
        }
    }

    pub fn status_message(&self) -> Option<&str> {
        match self {
            Self::Pending(_) => None,
            Self::Unknown(_) => Some("Launch outcome unknown"),
            Self::Failed(error) => Some(error),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct BotEditorRequest {
    pub key: TabId,
    pub definition: Option<AgentProfileDefinition>,
    pub remove: bool,
}

#[derive(Clone, PartialEq)]
pub struct BotState {
    pub catalog: Option<Result<AgentCatalog, String>>,
    pub expanded: bool,
    pub runs: HashMap<TabId, BotRun>,
    pub acknowledged_stops: HashSet<TabId>,
    pub editor: Option<BotEditorRequest>,
    catalog_generation: u64,
}

impl Default for BotState {
    fn default() -> Self {
        Self {
            catalog: None,
            expanded: true,
            runs: HashMap::new(),
            acknowledged_stops: HashSet::new(),
            editor: None,
            catalog_generation: 0,
        }
    }
}

impl BotState {
    pub fn ensure_catalog(station: AppStation) {
        if station.peek().bots.catalog_generation == 0 {
            Self::refresh_catalog(station);
        }
    }

    pub fn refresh_catalog(mut station: AppStation) {
        let Some(backend) = station.peek().backend.clone() else {
            return;
        };
        let generation = {
            let mut state = station.write_channel(AppChannel::Bots);
            let generation = state.bots.catalog_generation.wrapping_add(1);
            state.bots.catalog_generation = generation;
            generation
        };

        spawn_in_window(async move {
            let result = backend
                .connection
                .agent_catalog()
                .await
                .map_err(String::from);
            let apply = {
                let bots = &station.peek().bots;
                bots.catalog_generation == generation && bots.catalog.as_ref() != Some(&result)
            };
            if apply {
                station.write_channel(AppChannel::Bots).bots.catalog = Some(result);
            }
        });
    }

    pub fn start(mut station: AppStation, profile: TabId) {
        let backend = {
            let state = station.peek();
            if state
                .bots
                .runs
                .get(&profile)
                .and_then(BotRun::panel)
                .is_some()
            {
                return;
            }
            state.backend.clone()
        };
        let Some(backend) = backend else {
            return;
        };
        let panel_id = TabId::new();
        station
            .write_channel(AppChannel::Bots)
            .bots
            .runs
            .insert(profile, BotRun::Pending(panel_id));

        spawn_in_window(async move {
            let result = backend
                .launch_agent(&LaunchAgentRequest {
                    target: AgentTarget::Standalone,
                    panel_id,
                    profile_id: profile,
                })
                .await;
            if station
                .peek()
                .bots
                .runs
                .get(&profile)
                .and_then(BotRun::panel)
                != Some(panel_id)
            {
                return;
            }
            let run = match result {
                Ok(()) => return,
                Err(error) if error.is_ambiguous_agent_launch() => BotRun::Unknown(panel_id),
                Err(error) => BotRun::Failed(error.to_string()),
            };
            station
                .write_channel(AppChannel::Bots)
                .bots
                .runs
                .insert(profile, run);
        });
    }

    pub fn reconcile(mut tabs: AppRadio, mut bots: AppRadio) {
        let state = tabs.read();
        let bot_state = bots.read();
        let completed: Vec<_> = bot_state
            .bots
            .runs
            .iter()
            .filter_map(|(profile, run)| {
                let panel = run.panel()?;
                state.tab(panel).map(|_| (*profile, panel))
            })
            .collect();
        drop(bot_state);
        drop(state);
        if completed.is_empty() {
            return;
        }

        {
            let mut state = bots.write();
            for (profile, _) in &completed {
                state.bots.runs.remove(profile);
            }
        }
        let mut state = tabs.write();
        for (_, panel) in completed {
            state.switch_to_tab(panel);
        }
    }

    pub fn acknowledge_stop(mut station: AppStation, id: TabId) {
        if !station.peek().bots.acknowledged_stops.contains(&id) {
            station
                .write_channel(AppChannel::Bots)
                .bots
                .acknowledged_stops
                .insert(id);
        }
    }

    pub fn acknowledge_stopped(mut station: AppStation) {
        let state = station.peek();
        let mut notifications = HashSet::new();
        for tab in &state.tabs {
            tab.panels.visit_leaves(&mut |leaf, _, _| {
                if let Some(AgentActivity::Stopped(id)) =
                    leaf.agent().and_then(|agent| agent.activity)
                {
                    notifications.insert(id);
                }
            });
        }
        let changed = state.bots.acknowledged_stops != notifications;
        drop(state);
        if changed {
            station
                .write_channel(AppChannel::Bots)
                .bots
                .acknowledged_stops = notifications;
        }
    }
}
