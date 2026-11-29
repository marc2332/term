#![cfg(target_os = "android")]

use std::sync::{
    Mutex,
    atomic::{AtomicI64, Ordering},
};

use android_activity::AndroidApp;
use async_channel::{Receiver, Sender};
use jni::{
    EnvUnowned, NativeMethod, jni_sig, jni_str,
    objects::{JClass, JObject},
};

/// An event delivered by `FreyaActivity` on the Android UI thread.
pub enum SystemEvent {
    /// Keyboard inset in physical pixels, including zero when hidden.
    KeyboardHeight(i32),
    Back,
}

static NEXT_RECEIVER: AtomicI64 = AtomicI64::new(1);
static SYSTEM_EVENTS: Mutex<Option<(i64, Sender<SystemEvent>)>> = Mutex::new(None);

/// Owns an active subscription to `FreyaActivity` events.
pub struct SystemEventRegistration(i64);

pub type SystemEventReceiver = Receiver<SystemEvent>;

impl SystemEventRegistration {
    /// Subscribes to events from the current `FreyaActivity`. Keep the guard alive and use one receiving loop.
    pub fn subscribe(app: &AndroidApp) -> Result<(Self, SystemEventReceiver), jni::errors::Error> {
        let id = NEXT_RECEIVER.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = async_channel::unbounded();
        if let Ok(mut events) = SYSTEM_EVENTS.lock() {
            *events = Some((id, sender));
        }
        let registration = Self(id);
        registration.connect(app)?;
        Ok((registration, receiver))
    }

    fn connect(&self, android_app: &AndroidApp) -> Result<(), jni::errors::Error> {
        // NativeActivity owns these JNI references for the lifetime of AndroidApp.
        let vm = unsafe { jni::JavaVM::from_raw(android_app.vm_as_ptr() as *mut _) };
        vm.attach_current_thread(|environment| {
            let activity =
                unsafe { JObject::from_raw(environment, android_app.activity_as_ptr() as *mut _) };
            let class = environment.get_object_class(&activity)?;
            // The static Java method and the Rust callback have the same JNI signature.
            unsafe {
                environment.register_native_methods(
                    class,
                    &[
                        NativeMethod::from_raw_parts(
                            jni_str!("onKeyboardHeight"),
                            jni_str!("(JI)V"),
                            Self::on_keyboard_height as *mut _,
                        ),
                        NativeMethod::from_raw_parts(
                            jni_str!("onBackRequested"),
                            jni_str!("(J)V"),
                            Self::on_back_requested as *mut _,
                        ),
                    ],
                )?;
            }
            environment.call_method(
                &activity,
                jni_str!("setFreyaEventReceiver"),
                jni_sig!("(J)V"),
                &[self.0.into()],
            )?;
            Ok(())
        })
    }

    extern "system" fn on_keyboard_height(
        _env: EnvUnowned<'_>,
        _class: JClass<'_>,
        receiver: i64,
        height: i32,
    ) {
        Self::send(receiver, SystemEvent::KeyboardHeight(height));
    }

    extern "system" fn on_back_requested(_env: EnvUnowned<'_>, _class: JClass<'_>, receiver: i64) {
        Self::send(receiver, SystemEvent::Back);
    }

    fn send(receiver: i64, event: SystemEvent) {
        if let Ok(events) = SYSTEM_EVENTS.lock()
            && let Some((id, sender)) = &*events
            && *id == receiver
        {
            let _ = sender.try_send(event);
        }
    }
}

impl Drop for SystemEventRegistration {
    fn drop(&mut self) {
        if let Ok(mut events) = SYSTEM_EVENTS.lock()
            && events.as_ref().is_some_and(|(id, _)| *id == self.0)
        {
            *events = None;
        }
    }
}
