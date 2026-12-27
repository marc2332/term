use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub use crate::resume::ResumeConfig;

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    pub listen: SocketAddr,
    pub data_dir: Option<PathBuf>,
    pub shell: Option<String>,
    pub resume: ResumeConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8787)),
            data_dir: None,
            shell: None,
            resume: ResumeConfig::default(),
        }
    }
}

impl ServerConfig {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("marcterm-server.toml")
    }

    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let default_path = Self::path();
        let config_path = path.unwrap_or(&default_path);
        let contents = match std::fs::read_to_string(config_path) {
            Ok(contents) => contents,
            Err(error) if path.is_none() && error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(format!("Cannot read {}: {error}", config_path.display())),
        };
        let config = toml::from_str(&contents)
            .map_err(|error| format!("Cannot parse {}: {error}", config_path.display()))?;

        tracing::info!(path = %config_path.display(), "Loaded server config");
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self
            .shell
            .as_ref()
            .is_some_and(|shell| shell.trim().is_empty())
        {
            return Err("Server shell must not be empty".into());
        }
        self.resume.validate()
    }
}
