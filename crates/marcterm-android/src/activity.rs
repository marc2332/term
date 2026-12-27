use std::path::PathBuf;

use crate::shell::{AndroidEnvironment, AndroidShell, KeyboardControl};
use freya::android::{AndroidExt, AndroidPlugin};
use freya::prelude::*;
use freya_android_host::{SystemEvent, SystemEventReceiver, SystemEventRegistration};
use freya_metrics_plugin::MetricsPlugin;
use marcterm_ui::Config;
use winit::{
    event_loop::EventLoop,
    platform::android::{EventLoopBuilderExtAndroid, activity::AndroidApp},
};

#[derive(Clone)]
struct AndroidClient {
    system_events: SystemEventReceiver,
    profile_path: PathBuf,
}

impl PartialEq for AndroidClient {
    fn eq(&self, other: &Self) -> bool {
        self.profile_path == other.profile_path
    }
}

impl Component for AndroidClient {
    fn render(&self) -> impl IntoElement {
        let platform = Platform::get();
        let scale_factor = platform.current_window().scale_factor;
        let mut keyboard_height = use_state(|| 0.0_f32);

        let (back_sender, back_requests) = use_hook(async_channel::unbounded);
        let system_events = self.system_events.clone();
        use_future(move || {
            let system_events = system_events.clone();
            let back_sender = back_sender.clone();
            async move {
                while let Ok(event) = system_events.recv().await {
                    match event {
                        SystemEvent::KeyboardHeight(height) => {
                            let scale = *scale_factor.peek() as f32;
                            keyboard_height.set_if_modified(height.max(0) as f32 / scale.max(0.1));
                        }
                        SystemEvent::Back => {
                            let _ = back_sender.try_send(());
                        }
                    }
                }
            }
        });

        use_provide_context(move || {
            KeyboardControl(
                (move |()| {
                    if let Err(error) = Platform::get().show_keyboard() {
                        eprintln!("Could not show Android keyboard: {error}");
                    }
                })
                .into(),
            )
        });

        AndroidShell {
            profile_path: self.profile_path.clone(),
            environment: AndroidEnvironment {
                keyboard_height: keyboard_height.into_readable(),
                safe_area: platform.content_padding().into(),
                back_requests: Some(back_requests),
            },
        }
    }
}

#[unsafe(no_mangle)]
fn android_main(android_app: AndroidApp) {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Failed to initialize the async runtime: {error}");
            return;
        }
    };
    let _runtime_guard = runtime.enter();
    let event_loop = match EventLoop::builder()
        .with_android_app(android_app.clone())
        .build()
    {
        Ok(event_loop) => event_loop,
        Err(error) => {
            eprintln!("Failed to initialize the Android event loop: {error}");
            return;
        }
    };
    let Some(data_directory) = android_app.internal_data_path() else {
        eprintln!("Android did not provide a private application data directory");
        return;
    };
    let profile_path = data_directory.join("devices.json");
    let (_registration, system_events) = match SystemEventRegistration::subscribe(&android_app) {
        Ok(events) => events,
        Err(error) => {
            eprintln!("Failed to subscribe to Android system events: {error}");
            return;
        }
    };
    launch(
        Config::with_terminal_font(LaunchConfig::new())
            .with_plugin(AndroidPlugin::new(android_app))
            .with_plugin(MetricsPlugin::default())
            .with_window(
                WindowConfig::new(move || AndroidClient {
                    system_events: system_events.clone(),
                    profile_path: profile_path.clone(),
                })
                .with_title("marcterm"),
            )
            .with_event_loop(event_loop),
    );
}
