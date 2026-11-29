use clap::Parser;
#[cfg(not(feature = "simulate-android"))]
use freya::borderless::BorderlessPlugin;
use freya::prelude::*;
use freya_metrics_plugin::MetricsPlugin;
#[cfg(feature = "simulate-android")]
use marcterm_android::shell::{AndroidEnvironment, AndroidShell};
use marcterm_desktop::shell::DesktopShell;
#[cfg(not(feature = "simulate-android"))]
use marcterm_desktop::shell::LocalServerLauncher;
#[cfg(not(feature = "simulate-android"))]
use marcterm_secrets::SecretString;
use marcterm_server::local::LocalServer;
use marcterm_ui::Config;
#[cfg(not(feature = "simulate-android"))]
use marcterm_ui::DeviceProfile;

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

    #[cfg(feature = "simulate-android")]
    launch_android_preview(cli.metrics);
    #[cfg(not(feature = "simulate-android"))]
    launch_desktop(cli.metrics);
}

#[cfg(not(feature = "simulate-android"))]
fn launch_desktop(metrics: bool) {
    let launch_config = Config::with_terminal_font(LaunchConfig::new())
        .with_plugin(BorderlessPlugin::new().with_corner_radius(12.))
        .with_plugin(MetricsPlugin::default().with_visible_performance(metrics))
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
                DesktopShell::default()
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

#[cfg(feature = "simulate-android")]
fn launch_android_preview(metrics: bool) {
    launch(
        Config::with_terminal_font(LaunchConfig::new())
            .with_plugin(MetricsPlugin::default().with_visible_performance(metrics))
            .with_window(
                WindowConfig::new(android_preview)
                    .with_title("Marcterm Android preview")
                    .with_size(430., 820.),
            ),
    );
}

#[cfg(feature = "simulate-android")]
fn android_preview() -> impl IntoElement {
    let (back, back_requests) = use_hook(async_channel::unbounded);
    let profile_path = DesktopShell::default().profile_path;

    let on_press = move |_| {
        let _ = back.try_send(());
    };

    rect()
        .expanded()
        .vertical()
        .content(Content::flex())
        .child(rect().expanded().child(AndroidShell {
            profile_path,
            environment: AndroidEnvironment {
                back_requests: Some(back_requests),
                ..AndroidEnvironment::default()
            },
        }))
        .child(
            Button::new()
                .width(Size::fill())
                .focusable(false)
                .on_press(on_press)
                .child("System Back"),
        )
}
