use freya::prelude::LaunchConfig;
use serde::Deserialize;

/// Configuration loaded from `marcterm.toml`.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// Initial font size in logical pixels.
    #[serde(default = "Config::default_font_size")]
    pub font_size: f32,

    /// Preferred terminal font family. Defaults to the bundled Maple Mono NF.
    #[serde(default)]
    pub font_family: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font_size: Self::default_font_size(),
            font_family: None,
        }
    }
}

impl Config {
    pub(crate) const TERMINAL_FONT_FAMILY: &str = "Maple Mono NF";

    pub fn with_terminal_font(launch_config: LaunchConfig) -> LaunchConfig {
        launch_config.with_font(
            Self::TERMINAL_FONT_FAMILY,
            include_bytes!("../assets/fonts/MapleMono-NF-Regular.ttf").as_slice(),
        )
    }

    fn default_font_size() -> f32 {
        if cfg!(any(target_os = "android", feature = "simulate-android")) {
            12.0
        } else {
            14.0
        }
    }

    pub fn path() -> std::path::PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("marcterm.toml")
    }

    /// Path to the config file, creating it empty if it does not exist yet.
    pub fn ensure_path() -> std::io::Result<std::path::PathBuf> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(path),
            Err(error) => Err(error),
        }
    }

    /// Load config from [`Config::path`], falling back to defaults on any error.
    pub fn load() -> Self {
        let path = Self::path();
        let contents = match std::fs::read_to_string(&path) {
            Ok(contents) => {
                tracing::info!("Loaded config from {}", path.display());
                contents
            }
            Err(error) => {
                tracing::warn!("Could not read config from {}: {error}", path.display());
                return Self::default();
            }
        };
        match toml::from_str(&contents) {
            Ok(config) => config,
            Err(error) => {
                tracing::error!("Failed to parse {}: {error}", path.display());
                Self::default()
            }
        }
    }
}
