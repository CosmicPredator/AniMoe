//! Shared AniMoe startup. Desktop `main.rs` and the Android `android_main`
//! wrapper both build a `gpui::Application` for their platform, resolve a
//! data directory, and hand both to [`run`].

mod assets;
mod credential;
mod http;
mod logging;
mod notifications;
mod tray;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, Pixels, QuitMode, Size, TitlebarOptions, WindowBounds,
    WindowOptions, point, px, size,
};
use ui::motion::{Pace, Stillness, apply};
use ui::{ActiveTheme as _, Look, Theme, ThemeOverrides, backdrop};
use views::Root;

const FIRST_SIZE: Size<Pixels> = size(px(1180.), px(720.));
const LEAST_SIZE: Size<Pixels> = size(px(480.), px(480.));
/// Matches the desktop file for launcher icons and window grouping on Linux.
const APP_ID: &str = "dev.animoe";
/// The directory this app's data lives in under the platform data dir.
#[cfg(not(target_os = "android"))]
const DATA_DIR: &str = "animoe";
/// The data directory from before the app was renamed to AniMoe. Migrated
/// once, at startup, by rename; never written to again.
#[cfg(not(target_os = "android"))]
const LEGACY_DATA_DIR: &str = "anilist-desktop";
/// The keyring service name from before the rename. Kept as a read-only
/// fallback so an existing install's stored token survives the rename.
const LEGACY_KEYRING_SERVICE: &str = "anilist-desktop";
/// The keyring service tokens are stored under now.
const KEYRING_SERVICE: &str = "animoe";

/// Resolves the desktop data directory, migrating a pre-rename install's
/// directory by rename on first run. If the rename fails (for example a
/// concurrent instance still holds the old directory open), the legacy
/// directory keeps serving rather than any data being lost or recreated
/// empty; the migration is retried on the next start.
#[cfg(not(target_os = "android"))]
pub fn default_data_dir() -> anyhow::Result<PathBuf> {
    let root = dirs::data_dir().ok_or_else(|| anyhow::anyhow!("no platform data directory"))?;
    let dir = root.join(DATA_DIR);
    if dir.exists() {
        return Ok(dir);
    }
    let legacy = root.join(LEGACY_DATA_DIR);
    if !legacy.is_dir() {
        return Ok(dir);
    }
    match std::fs::rename(&legacy, &dir) {
        Ok(()) => {
            log::info!(
                "data: migrated data directory {} to {}",
                legacy.display(),
                dir.display()
            );
            Ok(dir)
        }
        Err(error) => {
            log::warn!(
                "data: cannot migrate data directory {} ({}); continuing with it",
                legacy.display(),
                error
            );
            Ok(legacy)
        }
    }
}

/// Runs the shared application on the given platform application, keeping all
/// persistent data under `data_dir`. Both the desktop binary and the Android
/// wrapper call this once; everything else is the same code on every target.
pub fn run(application: gpui::Application, data_dir: PathBuf) -> anyhow::Result<()> {
    std::fs::create_dir_all(&data_dir)?;

    // Logging first, so every later failure leaves a trace.
    logging::init(&data_dir)?;

    // Must happen before any reqwest::Client is built. `ring` is the
    // deliberate provider choice (matching the reference stack) even while rustls marks it
    // deprecated for missing post-quantum support.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let io = state::Io::new()?;
    // The image cache root must exist before the client installs its disk
    // cache; the handle is cloned before `io` moves into `StateDeps`.
    let image_cache_root = image_cache_root(&data_dir);
    let db = storage::Database::open_in(&data_dir)?;
    let transport = Arc::new(anilist::transport::ReqwestTransport::new(
        Duration::from_secs(15),
        Duration::from_secs(5),
    )?);
    let throttle = Arc::new(anilist::RateLimiter::new(
        anilist::RateLimitConfig::default(),
    ));
    let token_source = anilist::TokenSource::new(None);
    let api = Arc::new(anilist::AniList::new(anilist::Config::new(
        transport.clone(),
        token_source,
        throttle,
    )));

    // Sign-in inputs (Authorization Code Grant) come from the local
    // `credential.rs` file, which `build.rs` validates before compiling:
    // missing or placeholder values fail the build. The client secret is
    // memory-only: never persisted and never logged.
    let auth = anilist::auth::AuthFlow::new(
        anilist::auth::AuthConfig {
            client_id: credential::CLIENT_ID.to_owned(),
            client_secret: anilist::auth::ClientSecret::new(credential::CLIENT_SECRET.to_owned()),
            // The redirect must exactly match the URI registered in the
            // AniList developer settings.
            redirect: anilist::auth::RedirectMode::Fixed(credential::REDIRECT_URI.to_owned()),
            callback_timeout: Duration::from_secs(300),
        },
        // One transport answers both the GraphQL endpoint and the token
        // exchange URL.
        transport,
    );
    let tokens = Arc::new(anilist::TokenVault::new(
        anilist::KeyringStore::with_legacy_fallback(KEYRING_SERVICE, LEGACY_KEYRING_SERVICE),
        anilist::FileStore::new(data_dir.join("token.bin")),
    ));

    let app = application
        .with_assets(assets::Assets)
        .with_http_client(Arc::new(http::Client::new(
            io.handle(),
            Some(image_cache_root),
        )));
    app.run(move |cx: &mut App| {
        if let Err(error) = assets::Assets.load_fonts(cx) {
            log::error!("assets: cannot load bundled fonts: {error:#}");
        }
        apply(Stillness::System, Pace::Base, cx);
        Theme::init(Look::default(), &ThemeOverrides::default(), cx);

        let notification_dir = data_dir.clone();
        state::init(
            cx,
            state::StateDeps {
                io,
                db,
                api,
                auth,
                tokens,
                data_dir,
            },
        );
        notifications::install(&notification_dir, cx);

        // The gate leads a signed-out session; Home opens a signed-in one.
        router::init(views::start_destination(cx), cx);
        let mut keys = input::bindings(&BTreeMap::new(), cx);
        if cx.platform_info().os == gpui::OperatingSystem::Android {
            // The Android Back button reaches GPUI as Escape. Register the
            // navigation fallback in the workspace context before the shared
            // bindings so menus, forms and text fields keep their own Escape
            // handling first.
            keys.insert(
                0,
                gpui::KeyBinding::new(
                    "escape",
                    input::NavigateBack,
                    Some(input::WORKSPACE_CONTEXT),
                ),
            );
        }
        cx.bind_keys(keys);

        // The tray decides whether the app can outlive its window at all: a
        // desktop without a tray has nothing to bring the window back with.
        let lingering = tray::install(show_window, cx);
        if lingering {
            cx.set_quit_mode(QuitMode::Explicit);
        }
        // Closing the last window is the close button's doing; whether that
        // means "hide into the tray" or "exit" is the persisted preference.
        cx.on_window_closed(move |cx, _| {
            if !cx.windows().is_empty() {
                return;
            }
            let close_to_tray =
                lingering && state::TraySettingStore::global(cx).read(cx).close_to_tray();
            if !close_to_tray {
                cx.quit();
            }
        })
        .detach();

        open_window(cx).detach();
    });
    Ok(())
}

/// Shows the window when it is closed or minimised, and raises it otherwise,
/// from the tray's menu or icon click.
fn show_window(cx: &mut App) {
    match cx.windows().first() {
        Some(window) => {
            window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        }
        None => open_window(cx).detach(),
    }
    cx.activate(true);
}

/// Opens the main window, resolving once it exists.
fn open_window(cx: &mut App) -> gpui::Task<()> {
    let bounds = WindowBounds::Windowed(Bounds::centered(None, FIRST_SIZE, cx));
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            window_background: backdrop(false, false),
            titlebar: Some(TitlebarOptions {
                title: Some(ui::APP_NAME.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(9.), px(9.))),
            }),
            is_movable: true,
            is_resizable: true,
            app_owns_titlebar_drag: true,
            app_id: Some(APP_ID.into()),
            icon: window_icon(),
            window_min_size: Some(LEAST_SIZE),
            // On Linux the app draws the whole frame: asking for client-side decorations
            // removes the desktop's title bar so the app's own bar is the title bar, with
            // its window controls. GPUI falls back to server decorations where the
            // compositor cannot do CSD (no compositor under X11), and the bar hides its
            // controls then since `window.window_decorations()` reports `Server`.
            // macOS and Windows hide their native title bar through
            // `TitlebarOptions::appears_transparent` instead, and the platform's
            // `request_decorations` is a no-op there.
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            window_decorations: Some(gpui::WindowDecorations::Client),
            ..Default::default()
        },
        |window, cx| {
            window.set_rem_size(cx.theme().font_size);
            cx.new(|cx| Root::new(window, cx))
        },
    );
    // gpui opens the window on the app's next turn, and the app cannot run without it.
    cx.spawn(async move |_| {
        opening.await.expect("failed to open the window");
    })
}

/// The bundled app icon as raw pixels, for the window's taskbar/dock entry
/// where the platform accepts one at window creation (X11).
fn window_icon() -> Option<Arc<gpui::BgraImage>> {
    const ICON: &[u8] = include_bytes!("../../../assets/icon/dev.animoe-256.png");
    let icon = image::load_from_memory(ICON).ok()?.to_rgba8();
    gpui::BgraImage::from_rgba(icon).ok().map(Arc::new)
}

/// The folder image covers are cached in, created up front so the HTTP
/// client's disk cache finds it on first write.
fn image_cache_root(data_dir: &Path) -> PathBuf {
    let root = data_dir.join("images");
    if let Err(error) = std::fs::create_dir_all(&root) {
        log::warn!("http: cannot create the image cache folder: {error}");
    }
    root
}
