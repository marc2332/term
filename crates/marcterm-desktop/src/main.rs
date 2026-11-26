use clap::Parser;
use freya::borderless::BorderlessPlugin;
use freya::prelude::*;
use freya_metrics_plugin::MetricsPlugin;
use marcterm_secrets::SecretString;
use marcterm_server::local::LocalServer;
use marcterm_ui::remote::LocalServerLauncher;
use marcterm_ui::{ClientApp, Config, DeviceProfile};

#[derive(Parser)]
#[command(name = "marcterm", about, version)]
struct Cli {
    /// Enable performance overlay
    #[arg(long)]
    metrics: bool,

    #[arg(long, hide = true)]
    run_local_server: bool,
}

fn main() {
    let cli = Cli::parse();
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .try_init();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Could not initialize the async runtime: {error}");
            std::process::exit(1);
        }
    };
    let _runtime_guard = runtime.enter();
    if cli.run_local_server {
        let result = runtime.block_on(LocalServer::serve());
        if let Err(error) = result {
            eprintln!("Could not run local server: {error}");
            std::process::exit(1);
        }
        return;
    }
    let launch_config = Config::with_terminal_font(LaunchConfig::new())
        .with_plugin(BorderlessPlugin::new().with_corner_radius(12.))
        .with_plugin(MetricsPlugin::default().with_visible_performance(cli.metrics))
        .with_window(
            WindowConfig::new(move || {
                use_provide_context(|| {
                    LocalServerLauncher(std::sync::Arc::new(|| {
                        let executable =
                            std::env::current_exe().map_err(|error| error.to_string())?;
                        let server = LocalServer::start(&executable)?;
                        Ok((
                            DeviceProfile {
                                id: format!("{}:local", server.id),
                                name: "Local server".into(),
                                endpoint: server.endpoint,
                            },
                            SecretString::from(server.api_key),
                        ))
                    }))
                });
                ClientApp::default()
            })
            .with_title("marcterm")
            .with_decorations(false)
            .with_transparency(true)
            .with_background(Color::TRANSPARENT)
            .with_app_id("io.marc.term")
            .with_size(1024., 768.)
            .with_min_size(400., 250.)
            .with_icon(LaunchConfig::window_icon(include_bytes!(
                "../../../icon.png"
            ))),
        );

    launch(launch_config);
}
