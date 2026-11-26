#![cfg(target_os = "android")]

use std::path::PathBuf;
use std::time::Duration;

use freya::android::{AndroidExt, AndroidPlugin};
use freya::prelude::*;
use freya_metrics_plugin::MetricsPlugin;
use jni::{jni_sig, jni_str, objects::JObject};
use marcterm_ui::{ClientApp, Config, KeyboardControl, KeyboardInset};
use winit::{
    event_loop::EventLoop,
    platform::android::{EventLoopBuilderExtAndroid, activity::AndroidApp},
};

fn keyboard_height(android_app: &AndroidApp) -> Result<i32, jni::errors::Error> {
    let virtual_machine = unsafe { jni::JavaVM::from_raw(android_app.vm_as_ptr() as *mut _) };
    virtual_machine.attach_current_thread(|environment| {
        let activity =
            unsafe { JObject::from_raw(environment, android_app.activity_as_ptr() as *mut _) };
        environment
            .call_method(
                &activity,
                jni_str!("terminalKeyboardHeight"),
                jni_sig!("()I"),
                &[],
            )?
            .i()
    })
}

#[derive(Clone)]
struct AndroidClient {
    android_app: AndroidApp,
    profile_path: PathBuf,
}
impl PartialEq for AndroidClient {
    fn eq(&self, other: &Self) -> bool {
        self.profile_path == other.profile_path
    }
}
impl Component for AndroidClient {
    fn render(&self) -> impl IntoElement {
        let mut height = use_state(|| 0_f32);
        use_provide_context(move || KeyboardInset(height));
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
        let android_app = self.android_app.clone();
        use_future(move || {
            let android_app = android_app.clone();
            async move {
                loop {
                    match keyboard_height(&android_app) {
                        Ok(pixels) => {
                            let scale =
                                *Platform::get().current_window().scale_factor.peek() as f32;
                            height.set_if_modified(pixels.max(0) as f32 / scale.max(0.1));
                        }
                        Err(error) => {
                            eprintln!("Could not read Android keyboard insets: {error}");
                            break;
                        }
                    }
                    async_io::Timer::after(Duration::from_millis(if *height.peek() > 0. {
                        16
                    } else {
                        50
                    }))
                    .await;
                }
            }
        });
        ClientApp {
            profile_path: self.profile_path.clone(),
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
    let client_app = android_app.clone();
    launch(
        Config::with_terminal_font(LaunchConfig::new())
            .with_plugin(AndroidPlugin::new(android_app))
            .with_plugin(MetricsPlugin::default())
            .with_window(
                WindowConfig::new(move || AndroidClient {
                    android_app: client_app.clone(),
                    profile_path: profile_path.clone(),
                })
                .with_title("marcterm"),
            )
            .with_event_loop(event_loop),
    );
}
