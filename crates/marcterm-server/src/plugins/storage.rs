use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::storage::AtomicFile;

const MAX_STORAGE_BYTES: usize = 1024 * 1024;
const MAX_VALUE_BYTES: usize = 64 * 1024;

#[derive(Default, Deserialize, Serialize)]
struct Document {
    version: u32,
    values: BTreeMap<String, Value>,
}

pub(crate) struct PluginStorage {
    directory: PathBuf,
    mutation: Arc<Mutex<()>>,
}

impl PluginStorage {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            mutation: Arc::new(Mutex::new(())),
        }
    }

    pub(crate) fn validate_id(id: &str) -> Result<(), String> {
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(
                "Plugin ID must contain 1 to 64 letters, digits, hyphens or underscores".into(),
            );
        }

        Ok(())
    }

    fn validate_key(key: &str) -> Result<(), String> {
        if key.is_empty() || key.len() > 512 || key.chars().any(char::is_control) {
            return Err("Invalid plugin storage key".into());
        }

        Ok(())
    }

    fn load(path: &std::path::Path) -> Result<Document, String> {
        match std::fs::read(path) {
            Ok(bytes) => {
                if bytes.len() > MAX_STORAGE_BYTES {
                    return Err("Plugin storage exceeds size limit".into());
                }

                let document: Document =
                    serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
                if document.version != 1 {
                    return Err("Unsupported plugin storage version".into());
                }

                Ok(document)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Document {
                version: 1,
                ..Document::default()
            }),
            Err(error) => Err(error.to_string()),
        }
    }

    pub(crate) async fn flush(&self) {
        let _mutation = self.mutation.lock().await;
    }

    pub(crate) async fn get(&self, plugin: String, key: String) -> Result<Value, String> {
        Self::validate_id(&plugin)?;
        Self::validate_key(&key)?;
        let path = self.directory.join(plugin).join("storage.json");
        tokio::task::spawn_blocking(move || {
            Ok(Self::load(&path)?
                .values
                .remove(&key)
                .unwrap_or(Value::Null))
        })
        .await
        .map_err(|error| error.to_string())?
    }

    pub(crate) async fn write(
        &self,
        plugin: String,
        key: String,
        value: Option<Value>,
    ) -> Result<(), String> {
        Self::validate_id(&plugin)?;
        Self::validate_key(&key)?;
        if let Some(value) = &value
            && serde_json::to_vec(value)
                .map_err(|error| error.to_string())?
                .len()
                > MAX_VALUE_BYTES
        {
            return Err("Plugin value exceeds size limit".into());
        }

        let mutation = self.mutation.clone().lock_owned().await;
        let path = self.directory.join(plugin).join("storage.json");
        tokio::task::spawn_blocking(move || {
            let _mutation = mutation;
            let mut document = Self::load(&path)?;
            match value {
                Some(value) => {
                    document.values.insert(key, value);
                }
                None => {
                    document.values.remove(&key);
                }
            }
            let contents = serde_json::to_string(&document).map_err(|error| error.to_string())?;
            if contents.len() > MAX_STORAGE_BYTES {
                return Err("Plugin namespace exceeds size limit".into());
            }

            AtomicFile::save(&path, &contents)
        })
        .await
        .map_err(|error| error.to_string())?
    }
}
