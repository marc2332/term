# Freya Android host

This Gradle library packages `dev.freyaui.android.FreyaActivity`, a `NativeActivity` host for Rust apps. It has no Marcterm dependencies.

Include the library as a Gradle project in your Android build and point `projectDir` to this directory. The root build supplies the `com.android.library` plugin version. Add `implementation(project(":freya-android"))` and select `dev.freyaui.android.FreyaActivity` in the app manifest. Set `android:enableOnBackInvokedCallback="true"` on the activity and keep the app's own `android.app.lib_name` metadata.

The companion Rust crate, `freya-android-host`, registers the JNI callbacks. Call `SystemEventRegistration::subscribe(&android_app)` and keep the returned guard alive while consuming the `SystemEventReceiver`. It delivers the initial keyboard height in physical pixels, later changes, and individual Back requests without polling. Consume the receiver in one loop, for example with `use_future` in your root component. Cloned receivers share the same queue and do not broadcast events. The app decides how to store keyboard height and handle Back. Freya's `AndroidPlugin` provides safe-area padding separately. Back dismisses a visible keyboard first. The Activity otherwise forwards committed Back requests to the app, which owns navigation. Android 12 uses the legacy callback. Android 13 and up use the system dispatcher.

Build the AAR with `./gradlew :freya-android:assembleRelease` from `crates/marcterm-android/AndroidApp`. The output is `crates/freya-android/build/outputs/aar/freya-android-release.aar`.
