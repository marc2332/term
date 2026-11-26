use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use rand::distributions::{Alphanumeric, DistString};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::auth::random_id;
use crate::storage::AtomicFile;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ApiKeyInfo {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ApiKey {
    #[serde(flatten)]
    pub info: ApiKeyInfo,
    digest: String,
}

pub struct ApiKeys {
    directory: PathBuf,
}

impl ApiKeys {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn create(&self, name: &str) -> Result<(ApiKeyInfo, String), String> {
        let name = name.trim();
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err("Key name must contain 1 to 128 bytes without control characters".into());
        }
        let _lock = self.lock()?;
        let mut keys = self.read()?;
        if keys.iter().any(|key| key.info.name == name) {
            return Err("An API key with this name already exists".into());
        }
        if keys.len() >= 128 {
            return Err("At most 128 API keys may be registered".into());
        }
        let secret = loop {
            let candidate = Alphanumeric.sample_string(&mut OsRng, 16);
            if candidate.bytes().any(|byte| byte.is_ascii_uppercase())
                && candidate.bytes().any(|byte| byte.is_ascii_lowercase())
                && candidate.bytes().any(|byte| byte.is_ascii_digit())
            {
                break candidate;
            }
        };
        let info = ApiKeyInfo {
            id: random_id()[..12].to_owned(),
            name: name.to_owned(),
        };
        keys.push(ApiKey {
            info: info.clone(),
            digest: Self::digest(&secret),
        });
        self.write(&keys)?;
        Ok((info, secret))
    }

    pub fn list(&self) -> Result<Vec<ApiKeyInfo>, String> {
        Ok(self.read()?.into_iter().map(|key| key.info).collect())
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _lock = self.lock()?;
        let mut keys = self.read()?;
        let index = keys
            .iter()
            .position(|key| key.info.id == id || key.info.name == id)
            .ok_or("API key not found")?;
        keys.remove(index);
        self.write(&keys)
    }

    pub(crate) fn read(&self) -> Result<Vec<ApiKey>, String> {
        let path = self.directory.join("api-keys.json");
        let contents = match std::fs::read(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("Cannot read API keys: {error}")),
        };
        serde_json::from_slice(&contents).map_err(|_| "Invalid API key store".into())
    }

    pub(crate) async fn read_async(&self) -> Result<Vec<ApiKey>, String> {
        let contents = match tokio::fs::read(self.directory.join("api-keys.json")).await {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("Cannot read API keys: {error}")),
        };
        serde_json::from_slice(&contents).map_err(|_| "Invalid API key store".into())
    }

    pub(crate) fn find<'a>(keys: &'a [ApiKey], secret: &str) -> Option<&'a ApiKey> {
        if secret.len() != 16 || !secret.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        let digest = Self::digest(secret);
        keys.iter()
            .find(|key| bool::from(key.digest.as_bytes().ct_eq(digest.as_bytes())))
    }

    fn digest(secret: &str) -> String {
        format!("{:x}", Sha256::digest(secret.as_bytes()))
    }

    fn write(&self, keys: &[ApiKey]) -> Result<(), String> {
        let contents = serde_json::to_string_pretty(keys).map_err(|error| error.to_string())?;
        AtomicFile::save(&self.directory.join("api-keys.json"), &contents)
    }

    fn lock(&self) -> Result<File, String> {
        std::fs::create_dir_all(&self.directory).map_err(|error| error.to_string())?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options
            .open(self.directory.join("api-keys.lock"))
            .map_err(|error| error.to_string())?;
        file.lock().map_err(|error| error.to_string())?;
        Ok(file)
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }
}
