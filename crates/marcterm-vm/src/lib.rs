mod plugin;
mod runtime;

use std::{path::PathBuf, sync::Arc};

use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::Value;

pub use runtime::PluginVm;

#[derive(Debug, Clone, PartialEq)]
pub enum HostRequest {
    StorageGet {
        key: String,
    },
    StorageSet {
        key: String,
        value: Value,
    },
    StorageDelete {
        key: String,
    },
    OpenPanel {
        workspace_session_id: String,
        command: Vec<String>,
        cwd: Option<PathBuf>,
    },
}

pub trait Host: Send + Sync + 'static {
    fn request(
        &self,
        plugin: String,
        request: HostRequest,
    ) -> BoxFuture<'static, Result<Value, String>>;
}

#[derive(Debug, Clone)]
pub struct PluginSpec {
    pub id: String,
    pub entry: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PluginInfo {
    pub id: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionInfo {
    pub plugin: String,
    pub name: String,
    pub title: String,
}

pub(crate) type SharedHost = Arc<dyn Host>;
