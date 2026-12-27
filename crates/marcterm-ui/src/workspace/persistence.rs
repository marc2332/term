use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::state::WorktreeGroup;
use crate::workspace::{WorkspaceBackend, current_backend};

pub struct StateDir;

impl StateDir {
    pub fn path() -> PathBuf {
        dirs::state_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("marcterm")
    }

    fn load_json<T: for<'de> Deserialize<'de>>(file: &str) -> Option<T> {
        Self::load_json_on(file, current_backend().as_deref())
    }

    fn load_json_on<T: for<'de> Deserialize<'de>>(
        file: &str,
        backend: Option<&WorkspaceBackend>,
    ) -> Option<T> {
        if let Some(backend) = backend {
            return serde_json::from_value(backend.load(file)?).ok();
        }

        let raw = std::fs::read_to_string(Self::path().join(file)).ok()?;
        serde_json::from_str(&raw).ok()
    }

    fn save_json<T: Serialize>(file: &str, value: &T) {
        Self::save_json_on(file, value, current_backend().as_deref());
    }

    fn save_json_on<T: Serialize>(file: &str, value: &T, backend: Option<&WorkspaceBackend>) {
        if let Some(backend) = backend {
            if let Ok(value) = serde_json::to_value(value) {
                backend.save(file, value);
            }
            return;
        }

        if let Err(error) = Self::persist_json(file, value) {
            tracing::warn!(%file, %error, "Could not save application state");
        }
    }

    fn persist_json<T: Serialize>(file: &str, value: &T) -> std::io::Result<()> {
        let directory = Self::path();
        std::fs::create_dir_all(&directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
        serde_json::to_writer_pretty(&mut temporary, value)?;
        temporary.flush()?;
        temporary.as_file().sync_all()?;
        temporary.persist(directory.join(file))?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentProject {
    pub root: PathBuf,
}

impl RecentProject {
    const FILE: &'static str = "projects.json";
    const MAX: usize = 7;

    pub fn load_all() -> Vec<Self> {
        let mut recent: Vec<Self> = StateDir::load_json(Self::FILE).unwrap_or_default();
        recent.truncate(Self::MAX);
        recent
    }

    pub fn touch(root: &Path) {
        let mut recent = Self::load_all();
        recent.retain(|project| project.root != root);
        recent.insert(
            0,
            Self {
                root: root.to_path_buf(),
            },
        );
        recent.truncate(Self::MAX);
        StateDir::save_json(Self::FILE, &recent);
    }

    pub fn remove(root: &Path) {
        let mut recent = Self::load_all();
        recent.retain(|project| project.root != root);
        StateDir::save_json(Self::FILE, &recent);
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProjectPrefs {
    root: PathBuf,
    #[serde(default)]
    pub groups: Vec<WorktreeGroup>,
}

impl ProjectPrefs {
    const FILE: &'static str = "project-prefs.json";

    pub fn load_on(root: &Path, backend: Option<&WorkspaceBackend>) -> Self {
        StateDir::load_json_on::<Vec<Self>>(Self::FILE, backend)
            .or_else(|| StateDir::load_json_on("archived.json", backend))
            .unwrap_or_default()
            .into_iter()
            .find(|entry| entry.root == root)
            .unwrap_or_default()
    }

    pub fn save_groups(root: &Path, groups: &[WorktreeGroup], backend: Option<&WorkspaceBackend>) {
        let mut entries: Vec<Self> = StateDir::load_json_on(Self::FILE, backend)
            .or_else(|| StateDir::load_json_on("archived.json", backend))
            .unwrap_or_default();
        let mut entry = entries
            .iter()
            .position(|entry| entry.root == root)
            .map(|index| entries.remove(index))
            .unwrap_or_else(|| Self {
                root: root.to_path_buf(),
                ..Default::default()
            });
        entry.groups = groups.to_vec();
        if !entry.groups.is_empty() {
            entries.push(entry);
        }
        StateDir::save_json_on(Self::FILE, &entries, backend);
    }
}
