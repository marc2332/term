use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};

use marcterm_server::api::{ServerState, router};
use marcterm_server::auth::{Auth, random_id};
use marcterm_server::config::ServerConfig;
use marcterm_server::keys::ApiKeys;
use marcterm_server::storage::AtomicFile;

#[derive(Parser)]
#[command(about = "Authenticated marcterm terminal server", version)]
struct Cli {
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long)]
    listen: Option<SocketAddr>,
    #[arg(long)]
    shell: Option<String>,
    #[arg(long)]
    data_dir: Option<PathBuf>,
    #[arg(
        long,
        help = "Load init.lua and enabled plugins from this directory instead of the default"
    )]
    plugins_dir: Option<PathBuf>,
    #[arg(long, help = "Enable Nagle's algorithm instead of TCP_NODELAY")]
    nagle: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Manage API keys")]
    Keys {
        #[command(subcommand)]
        command: KeyCommand,
    },
}

#[derive(Subcommand)]
enum KeyCommand {
    Create { name: String },
    List,
    Remove { id: String },
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        if let Ok(mut terminate) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = terminate.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn run(cli: Cli) -> Result<(), String> {
    let mut config = ServerConfig::load(cli.config.as_deref())?;
    if let Some(listen) = cli.listen {
        config.listen = listen;
    }
    if let Some(shell) = &cli.shell {
        config.shell = Some(shell.clone());
    }
    if let Some(data_dir) = &cli.data_dir {
        config.data_dir = Some(data_dir.clone());
    }
    if let Some(directory) = cli.plugins_dir {
        config.plugins_dir = Some(directory);
    }
    config.validate()?;
    let data_dir = config
        .data_dir
        .take()
        .or_else(|| {
            dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .map(|path| path.join("marcterm/server"))
        })
        .ok_or("Cannot determine the server data directory, use --data-dir")?;
    std::fs::create_dir_all(&data_dir).map_err(|error| {
        format!(
            "Cannot create server data directory {}: {error}",
            data_dir.display()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    let _server_lock = if cli.command.is_none() {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options
            .open(data_dir.join("server.lock"))
            .map_err(|error| error.to_string())?;
        file.try_lock()
            .map_err(|_| "Another server is already using this data directory")?;
        Some(file)
    } else {
        None
    };
    let keys = ApiKeys::new(data_dir.clone());
    if let Some(command) = &cli.command {
        match command {
            Command::Keys { command } => match command {
                KeyCommand::Create { name } => {
                    let (info, secret) = keys.create(name)?;
                    println!("Created API key {} ({})", info.name, info.id);
                    println!("{secret}");
                    println!("Save this key now. It will not be shown again.");
                }
                KeyCommand::List => {
                    for key in keys.list()? {
                        println!("{}\t{}", key.id, key.name);
                    }
                }
                KeyCommand::Remove { id } => {
                    keys.remove(id)?;
                    println!("API key removed.");
                }
            },
        }
        return Ok(());
    }
    if keys.list()?.is_empty() {
        println!("No API keys configured. Use marcterm-server keys create NAME to create one.");
    }
    let identity_path = data_dir.join("server.id");
    let server_id = match std::fs::read_to_string(&identity_path) {
        Ok(identity) if identity.len() == 64 => identity,
        Ok(_) => return Err("Invalid server identity file".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let identity = random_id();
            AtomicFile::save(&identity_path, &identity)?;
            identity
        }
        Err(error) => return Err(error.to_string()),
    };
    let state = ServerState::new(Auth::new(data_dir), server_id)
        .with_shell(config.shell)
        .with_resume(config.resume);
    let listener = TcpListener::bind(config.listen).map_err(|error| error.to_string())?;
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    let report_address = if address.ip().is_unspecified() {
        SocketAddr::new(
            if address.is_ipv4() {
                std::net::Ipv4Addr::LOCALHOST.into()
            } else {
                std::net::Ipv6Addr::LOCALHOST.into()
            },
            address.port(),
        )
    } else {
        address
    };
    state
        .initialize_plugins(config.plugins_dir, Some(format!("http://{report_address}")))
        .await?;
    let handle = axum_server::Handle::new();
    let shutdown_handle = handle.clone();
    let shutdown_state = state.clone();
    let shutdown = tokio::spawn(async move {
        shutdown_signal().await;
        shutdown_state.shutdown().await;
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(2)));
    });
    let statistics_state = state.clone();
    let statistics = tokio::spawn(async move {
        statistics_state.log_statistics().await;
    });
    println!("marcterm server listening on http://{address}");
    let application = router(state.clone());
    let server = axum_server::from_tcp(listener)
        .map_err(|error| error.to_string())?
        .handle(handle);
    let result = if cli.nagle {
        server.serve(application.into_make_service()).await
    } else {
        server
            .acceptor(axum_server::accept::NoDelayAcceptor::new())
            .serve(application.into_make_service())
            .await
    };
    shutdown.abort();
    statistics.abort();
    state.shutdown().await;
    result.map_err(|error| error.to_string())
}

#[tokio::main]
async fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "marcterm_server=info,marcterm_session::resume=info,marcterm_projects=info",
        )
    });
    if let Err(error) = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init()
    {
        eprintln!("Could not initialize request logging: {error}");
        return ExitCode::FAILURE;
    }
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("marcterm-server: {error}");
            ExitCode::FAILURE
        }
    }
}
