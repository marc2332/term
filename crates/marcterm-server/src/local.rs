use std::fs::{File, OpenOptions};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::api::{ServerState, router};
use crate::auth::{Auth, random_id};
use crate::config::ServerConfig;
use crate::keys::ApiKeys;
use crate::storage::AtomicFile;

#[derive(Serialize, Deserialize)]
pub struct LocalServer {
    pub id: String,
    pub endpoint: String,
    pub api_key: String,
}

impl LocalServer {
    pub fn directory() -> Result<PathBuf, String> {
        dirs::state_dir()
            .or_else(dirs::data_local_dir)
            .map(|path| path.join("marcterm/local-server"))
            .ok_or_else(|| "Cannot determine the local server data directory".into())
    }

    fn lock(directory: &Path, name: &str) -> Result<File, String> {
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
                .map_err(|error| error.to_string())?;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(directory.join(name))
            .map_err(|error| error.to_string())
    }

    pub fn start(executable: &Path) -> Result<Self, String> {
        let directory = Self::directory()?;
        let launch_lock = Self::lock(&directory, "launch.lock")?;
        launch_lock.lock().map_err(|error| error.to_string())?;
        let server_lock = Self::lock(&directory, "server.lock")?;
        let descriptor = directory.join("connection.json");
        match server_lock.try_lock() {
            Ok(()) => {
                match std::fs::remove_file(&descriptor) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.to_string()),
                }
                drop(server_lock);
                let mut command = Command::new(executable);
                command
                    .arg("--run-local-server")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    command.process_group(0);
                }
                let mut child = command
                    .spawn()
                    .map_err(|error| format!("Could not start local server: {error}"))?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(error) => return Err(error.to_string()),
        }
        let started = Instant::now();
        loop {
            match std::fs::read(&descriptor) {
                Ok(contents) => {
                    return serde_json::from_slice(&contents).map_err(|error| error.to_string());
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
            if started.elapsed() >= Duration::from_secs(10) {
                return Err("Local server did not start within 10 seconds".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub async fn serve() -> Result<(), String> {
        let directory = Self::directory()?;
        let server_lock = Self::lock(&directory, "server.lock")?;
        server_lock.try_lock().map_err(|error| error.to_string())?;
        let identity_path = directory.join("server.id");
        let id = match std::fs::read_to_string(&identity_path) {
            Ok(id) => id,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let id = random_id();
                AtomicFile::save(&identity_path, &id)?;
                id
            }
            Err(error) => return Err(error.to_string()),
        };
        let keys = ApiKeys::new(directory.clone());
        if keys.list()?.iter().any(|key| key.name == "Local desktop") {
            keys.remove("Local desktop")?;
        }
        let (_, api_key) = keys.create("Local desktop")?;
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| error.to_string())?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let endpoint = format!(
            "http://{}",
            listener.local_addr().map_err(|error| error.to_string())?
        );
        let config = ServerConfig::load(None)?;
        config.validate()?;
        let state = ServerState::new(Auth::new(directory.clone()), id.clone())
            .with_shell(config.shell)
            .with_resume(config.resume);
        state
            .initialize_plugins(config.plugins_dir, Some(endpoint.clone()))
            .await?;
        let connection = Self {
            id,
            endpoint,
            api_key,
        };
        let server = axum_server::from_tcp(listener).map_err(|error| error.to_string())?;
        AtomicFile::save(
            &directory.join("connection.json"),
            &serde_json::to_string(&connection).map_err(|error| error.to_string())?,
        )?;
        let handle = axum_server::Handle::new();
        let shutdown_handle = handle.clone();
        let shutdown_state = state.clone();
        let shutdown = tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            shutdown_state.shutdown().await;
            shutdown_handle.graceful_shutdown(Some(Duration::from_secs(2)));
        });
        let result = server
            .handle(handle)
            .acceptor(axum_server::accept::NoDelayAcceptor::new())
            .serve(router(state.clone()).into_make_service())
            .await;
        shutdown.abort();
        state.shutdown().await;
        let _ = std::fs::remove_file(directory.join("connection.json"));
        result.map_err(|error| error.to_string())
    }
}
