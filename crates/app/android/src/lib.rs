//! Android entry point for AniMoe. The UI, state and business logic live in
//! the shared `app` crate; this crate only supplies the Android platform
//! application and data directory, then calls `app::run`.

#[cfg(target_os = "android")]
mod android {
    use android_activity::AndroidApp;

    /// Called by `android-activity` on the native activity thread. Blocks for
    /// the lifetime of the activity while GPUI drives the event loop.
    #[unsafe(no_mangle)]
    pub fn android_main(android_app: AndroidApp) {
        // Store the activity/JVM and build the global platform before the
        // application needs JNI-backed services (IME, insets, file picker,
        // clipboard, notifications).
        let _platform = gpui_mobile::android::jni::init_platform(&android_app);

        // reqwest uses rustls-platform-verifier on Android. Its verifier needs
        // the JVM/Context handles before the first HTTPS request; without this
        // every request (starting with the sign-in token exchange) panics.
        // The matching Java CertificateVerifier ships in the bundled
        // org.rustls:rustls-platform-verifier AAR.
        if let Err(error) = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            rustls_platform_verifier::android::init_with_env(env, activity)
                .map_err(|error| error.to_string())
        }) {
            log::error!("rustls-platform-verifier initialization failed: {error}");
        }

        let Some(shared) = gpui_mobile::android::jni::shared_platform() else {
            return;
        };

        let Some(data_root) = android_app.internal_data_path() else {
            return;
        };
        let data_dir = data_root.join("animoe");

        let application = gpui_mobile::gpui::Application::with_platform(shared.into_rc());
        if let Err(error) = app::run(application, data_dir) {
            // The shared logger may not be installed if startup failed early;
            // this still reaches logcat through android-activity's stderr?
            log::error!("AniMoe failed to start: {error:#}");
        }
    }
}
