use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use async_fs::unix::OpenOptionsExt;
use async_fs::{self as fs, OpenOptions};
use futures::io::{AsyncReadExt, AsyncWriteExt};
use marcterm_client::normalize_endpoint;
use serde::{Deserialize, Serialize};

const MAX_PROFILE_BYTES: usize = 1024 * 1024;
static NEXT_TEMPORARY_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub id: String,
    pub name: String,
    pub endpoint: String,
}

impl DeviceProfile {
    pub(crate) fn normalize(&mut self) -> Result<(), String> {
        self.endpoint = normalize_endpoint(&self.endpoint)?;
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() {
            self.name = self.endpoint.clone();
        }
        if self.name.len() > 128 {
            return Err("Device name must be at most 128 bytes".into());
        }
        Ok(())
    }

    pub(crate) fn server_id(&self) -> Option<&str> {
        if self.id.is_empty() {
            return None;
        }
        Some(
            self.id
                .split_once(':')
                .map_or(self.id.as_str(), |(server_id, _)| server_id),
        )
    }

    pub async fn load(path: &Path) -> Result<Vec<Self>, String> {
        let file = match fs::File::open(path).await {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        };
        let mut contents = Vec::new();
        file.take(MAX_PROFILE_BYTES as u64 + 1)
            .read_to_end(&mut contents)
            .await
            .map_err(|error| error.to_string())?;
        Self::validate_length(&contents)?;
        serde_json::from_slice(&contents)
            .map_err(|error| format!("Cannot read saved devices: {error}"))
    }

    pub async fn save(path: &Path, profiles: &[Self]) -> Result<(), String> {
        let contents = serde_json::to_vec_pretty(profiles).map_err(|error| error.to_string())?;
        Self::validate_length(&contents)?;
        let parent = Self::parent(path);
        fs::create_dir_all(parent)
            .await
            .map_err(|error| error.to_string())?;

        let (temporary_path, mut file) = loop {
            let identifier = NEXT_TEMPORARY_ID.fetch_add(1, Ordering::Relaxed);
            let temporary_path =
                parent.join(format!(".devices-{}-{identifier}.tmp", std::process::id()));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);

            match options.open(&temporary_path).await {
                Ok(file) => break (temporary_path, file),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        };

        let result = async {
            file.write_all(&contents).await?;
            file.flush().await?;
            file.sync_all().await?;
            drop(file);
            fs::rename(&temporary_path, path).await
        }
        .await;

        if result.is_err() {
            let _ = fs::remove_file(&temporary_path).await;
        }
        result.map_err(|error| error.to_string())
    }

    fn parent(path: &Path) -> &Path {
        path.parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    fn validate_length(contents: &[u8]) -> Result<(), String> {
        if contents.len() > MAX_PROFILE_BYTES {
            return Err("Device profile file exceeds 1 MiB".into());
        }
        Ok(())
    }
}
