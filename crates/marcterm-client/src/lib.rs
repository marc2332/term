mod control;
mod projects;
pub use control::{ControlHandle, ControlState, WorkspaceResponse};

mod transport;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use marcterm_projects::{ProjectInfo, Worktree};
use marcterm_protocol::{
    API_PROTOCOL_VERSION, AgentCatalog, AgentProfileDefinition, AgentProfileDraft,
    LaunchAgentRequest, LayoutDocument, TabId, UpdateAgentProfile,
};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

pub use transport::{StreamCommand, StreamEvent, TerminalEvents, TerminalStream};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub cwd: String,
    pub rows: u16,
    pub columns: u16,
    pub controller_attached: bool,
    pub root_is_shell: bool,
    pub exited: bool,
    pub exit_code: Option<u32>,
    pub first_sequence: u64,
    pub next_sequence: u64,
}

pub use marcterm_protocol::WorkspaceSessionInfo;

#[derive(Clone, Debug, Deserialize)]
pub struct WorkspaceLayout {
    pub revision: u64,
    pub snapshot: Option<Value>,
}

pub fn normalize_endpoint(address: &str) -> Result<String, String> {
    let address = address.trim();
    let candidate = if address.contains("://") {
        address.to_owned()
    } else {
        format!("http://{address}")
    };
    let mut url = Url::parse(&candidate).map_err(|_| "Enter a valid server URL")?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return Err("Use a server origin without credentials, path, query, or fragment".into());
    }
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Use an HTTP or HTTPS server URL".into());
    }
    url.set_path("/");
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

#[derive(Debug)]
pub struct RequestError {
    pub status: Option<StatusCode>,
    message: String,
}

impl RequestError {
    pub fn is_unauthorized(&self) -> bool {
        self.status == Some(StatusCode::UNAUTHORIZED)
    }

    pub fn is_ambiguous_agent_launch(&self) -> bool {
        self.status
            .is_none_or(|status| status.is_server_error() || status == StatusCode::CONFLICT)
    }

    fn transport(error: impl ToString) -> Self {
        Self {
            status: None,
            message: error.to_string(),
        }
    }
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RequestError {}

impl From<RequestError> for String {
    fn from(error: RequestError) -> Self {
        error.message
    }
}

#[derive(Deserialize)]
struct ServerIdentity {
    server_id: String,
    protocol_version: u64,
}

#[derive(Deserialize)]
struct LoginResponse {
    token: String,
}

#[derive(Deserialize)]
struct ServerInfo {
    server_id: String,
}

#[derive(Deserialize)]
struct DirectoryValidation {
    is_directory: bool,
}

pub(crate) struct ConnectionInner {
    endpoint: String,
    server_id: String,
    token: String,
    http: Client,
    control: tokio::sync::OnceCell<ControlHandle>,
    workspace_session: Option<String>,
}

#[derive(Clone)]
pub struct Connection(Arc<ConnectionInner>);

impl PartialEq for Connection {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Connection {
    const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

    async fn response_json<T: DeserializeOwned>(response: Response) -> Result<T, String> {
        Self::response_json_classified(response)
            .await
            .map_err(Into::into)
    }

    async fn response_json_classified<T: DeserializeOwned>(
        mut response: Response,
    ) -> Result<T, RequestError> {
        let status = response.status();
        if response
            .content_length()
            .is_some_and(|length| length > Self::MAX_RESPONSE_BYTES as u64)
        {
            return Err(RequestError::transport("Server response exceeds 8 MiB"));
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(RequestError::transport)? {
            if chunk.len() > Self::MAX_RESPONSE_BYTES - bytes.len() {
                return Err(RequestError::transport("Server response exceeds 8 MiB"));
            }
            bytes.extend_from_slice(&chunk);
        }

        if !status.is_success() {
            let body = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
            return Err(RequestError {
                status: Some(status),
                message: body["error"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Server returned {status}")),
            });
        }

        if status == StatusCode::NO_CONTENT || bytes.is_empty() {
            return serde_json::from_value(Value::Null).map_err(RequestError::transport);
        }

        serde_json::from_slice(&bytes).map_err(|_| {
            RequestError::transport(format!("Server returned invalid JSON ({status})"))
        })
    }

    pub async fn connect(
        endpoint: &str,
        api_key: &str,
        expected_server_id: Option<&str>,
    ) -> Result<Self, String> {
        if api_key.len() != 16 || !api_key.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err("Enter a 16-character API key containing letters and numbers".into());
        }
        Self::authenticate(endpoint, expected_server_id, json!({"api_key": api_key})).await
    }

    async fn authenticate(
        endpoint: &str,
        expected_server_id: Option<&str>,
        credentials: Value,
    ) -> Result<Self, String> {
        let endpoint = normalize_endpoint(endpoint)?;
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        let identity: ServerIdentity = Self::response_json(
            http.get(format!("{endpoint}/api/identity"))
                .send()
                .await
                .map_err(|error| error.to_string())?,
        )
        .await?;
        if identity.protocol_version != API_PROTOCOL_VERSION {
            return Err("Server uses an incompatible protocol. Restart the local server or update the remote server to use sessions.".into());
        }
        let server_id = identity.server_id;
        if expected_server_id.is_some_and(|expected| expected != server_id) {
            return Err("Server identity does not match the expected server".into());
        }
        let login: LoginResponse = Self::response_json(
            http.post(format!("{endpoint}/api/login"))
                .json(&credentials)
                .send()
                .await
                .map_err(|error| error.to_string())?,
        )
        .await?;
        if login.token.len() != 64 {
            return Err("Invalid login response".into());
        }
        let token = login.token;
        let connection = Self(Arc::new(ConnectionInner {
            endpoint,
            server_id,
            token,
            http,
            control: tokio::sync::OnceCell::new(),
            workspace_session: None,
        }));
        let authenticated: ServerInfo = connection.get("/api/info").await?;
        if authenticated.server_id != connection.server_id() {
            let _ = connection.logout().await;
            return Err("Server identity changed during login".into());
        }
        Ok(connection)
    }

    pub fn server_id(&self) -> &str {
        &self.0.server_id
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self
            .0
            .http
            .request(method, format!("{}{path}", self.0.endpoint))
            .bearer_auth(&self.0.token);
        match &self.0.workspace_session {
            Some(id) => request.header("x-marcterm-session", id),
            None => request,
        }
    }

    async fn get_classified<T: DeserializeOwned>(&self, path: &str) -> Result<T, RequestError> {
        let response = self
            .request(Method::GET, path)
            .send()
            .await
            .map_err(RequestError::transport)?;
        Self::response_json_classified(response).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        self.get_classified(path).await.map_err(Into::into)
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, value: Value) -> Result<T, String> {
        self.send_json(Method::POST, path, value).await
    }

    async fn send_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        value: Value,
    ) -> Result<T, String> {
        self.send_classified(method, path, &value)
            .await
            .map_err(Into::into)
    }

    async fn send_classified<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        value: &impl Serialize,
    ) -> Result<T, RequestError> {
        let response = self
            .request(method, path)
            .json(value)
            .send()
            .await
            .map_err(RequestError::transport)?;
        Self::response_json_classified(response).await
    }

    pub async fn agent_catalog(&self) -> Result<AgentCatalog, RequestError> {
        self.get_classified("/api/sessions/agents").await
    }

    pub async fn launch_agent(
        &self,
        request: &LaunchAgentRequest,
    ) -> Result<LayoutDocument, RequestError> {
        self.send_classified(Method::POST, "/api/sessions/agents", request)
            .await
    }

    pub async fn agent_profile(&self, id: TabId) -> Result<AgentProfileDefinition, RequestError> {
        self.get_classified(&format!("/api/agent-profiles/{id}"))
            .await
    }

    pub async fn create_agent_profile(
        &self,
        draft: &AgentProfileDraft,
    ) -> Result<AgentProfileDefinition, RequestError> {
        self.send_classified(Method::POST, "/api/agent-profiles", draft)
            .await
    }

    pub async fn update_agent_profile(
        &self,
        id: TabId,
        request: &UpdateAgentProfile,
    ) -> Result<AgentProfileDefinition, RequestError> {
        self.send_classified(Method::PUT, &format!("/api/agent-profiles/{id}"), request)
            .await
    }

    pub async fn remove_agent_profile(&self, id: TabId, revision: u64) -> Result<(), RequestError> {
        let response = self
            .request(Method::DELETE, &format!("/api/agent-profiles/{id}"))
            .query(&[("revision", revision)])
            .send()
            .await
            .map_err(RequestError::transport)?;
        Self::response_json_classified(response).await
    }

    pub async fn control(&self) -> ControlHandle {
        self.0
            .control
            .get_or_init(|| async {
                ControlHandle::start(
                    self.0.endpoint.clone(),
                    self.0.token.clone(),
                    self.0.workspace_session.clone(),
                )
            })
            .await
            .clone()
    }

    pub fn watch_worktrees(&self, projects: HashSet<PathBuf>) {
        if let Some(control) = self.0.control.get() {
            control.watch_worktrees(projects);
        }
    }

    pub async fn workspace_sessions(&self) -> Result<Vec<WorkspaceSessionInfo>, RequestError> {
        self.get_classified("/api/workspaces").await
    }

    pub async fn create_workspace_session(
        &self,
        name: &str,
    ) -> Result<WorkspaceSessionInfo, String> {
        self.post("/api/workspaces", json!({"name": name})).await
    }

    pub async fn rename_workspace_session(
        &self,
        id: &str,
        name: &str,
    ) -> Result<WorkspaceSessionInfo, String> {
        self.for_workspace_session(id)?
            .send_json(Method::PATCH, "/api/workspaces/name", json!({"name": name}))
            .await
    }

    pub async fn remove_workspace_session(&self, id: &str) -> Result<(), String> {
        let response = self
            .for_workspace_session(id)?
            .request(Method::DELETE, "/api/workspaces")
            .send()
            .await
            .map_err(|error| error.to_string())?;
        Self::response_json(response).await
    }

    pub fn for_workspace_session(&self, id: &str) -> Result<Self, String> {
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err("Invalid session ID".into());
        }
        Ok(Self(Arc::new(ConnectionInner {
            endpoint: self.0.endpoint.clone(),
            server_id: self.0.server_id.clone(),
            token: self.0.token.clone(),
            http: self.0.http.clone(),
            control: tokio::sync::OnceCell::new(),
            workspace_session: Some(id.to_owned()),
        })))
    }

    pub async fn workspace_layout(&self) -> Result<WorkspaceLayout, String> {
        self.get("/api/workspace/layout").await
    }

    pub async fn save_workspace_layout(
        &self,
        revision: u64,
        snapshot: Value,
    ) -> Result<Option<WorkspaceLayout>, String> {
        let response = self
            .request(Method::PUT, "/api/workspace/layout")
            .json(&json!({"revision": revision, "snapshot": snapshot}))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if response.status() == reqwest::StatusCode::CONFLICT {
            return Ok(None);
        }
        Self::response_json(response).await.map(Some)
    }

    pub async fn workspace_files(&self) -> Result<serde_json::Map<String, Value>, String> {
        self.get("/api/workspace").await
    }

    pub async fn save_workspace_file(&self, name: &str, value: Value) -> Result<(), String> {
        Self::response_json::<Value>(
            self.request(Method::PUT, &format!("/api/workspace/{name}"))
                .json(&value)
                .send()
                .await
                .map_err(|error| error.to_string())?,
        )
        .await
        .map(|_| ())
    }

    pub async fn detect_project(&self, path: &Path) -> Result<ProjectInfo, String> {
        self.post("/api/projects/detect", json!({"path": path}))
            .await
    }

    pub async fn worktrees(
        &self,
        main: PathBuf,
        skip_diffs: Vec<String>,
        skip_all: bool,
    ) -> Result<Vec<Worktree>, String> {
        self.post(
            "/api/projects/worktrees",
            json!({"main": main, "skip_diffs": skip_diffs, "skip_all": skip_all}),
        )
        .await
    }

    pub async fn is_directory(&self, path: &Path) -> Result<bool, String> {
        self.post::<DirectoryValidation>("/api/paths/validate", json!({"path": path}))
            .await
            .map(|response| response.is_directory)
    }

    pub async fn session(&self, id: &str) -> Result<SessionInfo, RequestError> {
        self.get_classified(&format!("/api/sessions/{id}")).await
    }

    pub async fn sessions(&self) -> Result<Vec<SessionInfo>, RequestError> {
        self.get_classified("/api/sessions").await
    }

    pub async fn create_session(&self, cwd: Option<String>) -> Result<SessionInfo, String> {
        self.create_session_with_size(cwd, 24, 80).await
    }

    pub async fn create_session_with_size(
        &self,
        cwd: Option<String>,
        rows: u16,
        columns: u16,
    ) -> Result<SessionInfo, String> {
        self.post(
            "/api/sessions",
            json!({"cwd": cwd, "rows": rows, "columns": columns, "restore_session_id": null}),
        )
        .await
    }

    pub async fn terminate(&self, session_id: &str) -> Result<(), String> {
        let response = self
            .request(Method::DELETE, &format!("/api/sessions/{session_id}"))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        Self::response_json::<Value>(response).await.map(|_| ())
    }

    pub fn disconnect_control(&self) {
        if let Some(control) = self.0.control.get() {
            control.close();
        }
    }

    pub async fn logout(&self) -> Result<(), String> {
        self.disconnect_control();
        Self::response_json::<Value>(
            self.request(Method::POST, "/api/logout")
                .send()
                .await
                .map_err(|error| error.to_string())?,
        )
        .await
        .map(|_| ())
    }

    pub async fn terminal(
        &self,
        session_id: String,
        observe: bool,
    ) -> Result<TerminalStream, String> {
        TerminalStream::connect(self.0.clone(), session_id, observe).await
    }
}
