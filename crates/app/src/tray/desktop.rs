//! The Windows and macOS tray: a native status-bar/taskbar icon with the
//! application's menu — the tracker's now-playing line, open the window and
//! quit. The platform work lives in `tray-icon`/`muda`, so both systems share
//! one menu and one event bridge into GPUI.

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use log::warn;
use state::{Tracker, tracker_status_label};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use ui::APP_NAME;

/// The stable identity of the icon where the platform remembers one.
const ID: &str = "animoe";
const SHOW_ID: &str = "animoe-show";
const QUIT_ID: &str = "animoe-quit";
/// The bundled logo every platform tray scales to its own size.
const TRAY_LOGO: &[u8] = include_bytes!("../../../../assets/icon/dev.animoe-128.png");

/// What a tray activation asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    /// Show or raise the main window.
    Show,
    /// Exit the app for real, bypassing close-to-tray.
    Quit,
}

/// The tray's visible state, mirrored onto the menu and the tooltip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Shown {
    now_playing: Option<String>,
}

struct Installed {
    _tray: Entity<Tray>,
}

impl Global for Installed {}

/// Sets up the tray icon and its menu. Returns whether the app may keep
/// running once its window closes, which it only does when the desktop has a
/// tray to bring it back from.
pub fn install(show: impl Fn(&mut App) + 'static, cx: &mut App) -> bool {
    let (sender, receiver) = mpsc::unbounded_channel();
    let tray = match DesktopTray::create() {
        Ok(tray) => tray,
        Err(error) => {
            warn!("tray: cannot create the system tray icon: {error:#}");
            return false;
        }
    };
    spawn_event_bridge(sender);
    let shown = shown(cx);
    let tray = cx.new(|cx| Tray::new(tray, receiver, shown, show, cx));
    cx.set_global(Installed { _tray: tray });
    true
}

/// The native icon, its menu and the menu item whose text follows the tracker.
struct DesktopTray {
    icon: TrayIcon,
    now_playing: MenuItem,
}

impl DesktopTray {
    fn create() -> Result<Self> {
        let icon = tray_icon()?;
        let now_playing = MenuItem::with_id("animoe-now-playing", "Nothing playing", false, None);
        let open = MenuItem::with_id(SHOW_ID, format!("Open {APP_NAME}"), true, None);
        let quit = MenuItem::with_id(QUIT_ID, "Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &now_playing,
            &PredefinedMenuItem::separator(),
            &open,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .context("cannot build the tray menu")?;

        let mut builder = TrayIconBuilder::new()
            .with_id(ID)
            .with_menu(Box::new(menu))
            .with_tooltip(APP_NAME)
            .with_icon(icon);
        // On Windows a left click opens the window directly and the menu is
        // on the right click; macOS keeps the menu on the status item click.
        #[cfg(target_os = "windows")]
        {
            builder = builder.with_menu_on_left_click(false);
        }
        let icon = builder.build().context("cannot create the tray icon")?;
        Ok(Self { icon, now_playing })
    }

    fn show(&self, shown: &Shown) {
        let line = shown
            .now_playing
            .clone()
            .unwrap_or_else(|| "Nothing playing".to_owned());
        self.now_playing.set_text(line);
        let tooltip = shown.now_playing.as_deref().unwrap_or(APP_NAME);
        let _ = self.icon.set_tooltip(Some(tooltip));
    }
}

/// The tray's bundled logo as an RGBA icon in the size native trays draw.
fn tray_icon() -> Result<Icon> {
    let source = image::load_from_memory(TRAY_LOGO)
        .context("cannot decode the bundled logo")?
        .to_rgba8();
    let size = 32u32;
    let scaled =
        image::imageops::resize(&source, size, size, image::imageops::FilterType::Lanczos3);
    let rgba = scaled.into_raw();
    #[cfg(target_os = "macos")]
    {
        Icon::from_rgba_with_scale(rgba, size, size, 2.0)
            .map_err(|error| anyhow::anyhow!("invalid tray icon: {error}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Icon::from_rgba(rgba, size, size)
            .map_err(|error| anyhow::anyhow!("invalid tray icon: {error}"))
    }
}

/// Bridges the native menu and click channels into the GPUI task below.
fn spawn_event_bridge(sender: UnboundedSender<Event>) {
    let menu_sender = sender.clone();
    let _ = std::thread::Builder::new()
        .name("animoe-tray-menu".into())
        .spawn(move || {
            while let Ok(event) = MenuEvent::receiver().recv() {
                let action = match event.id.0.as_str() {
                    SHOW_ID => Some(Event::Show),
                    QUIT_ID => Some(Event::Quit),
                    _ => None,
                };
                if let Some(action) = action {
                    if menu_sender.send(action).is_err() {
                        break;
                    }
                }
            }
        });

    #[cfg(target_os = "windows")]
    {
        use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
        let click_sender = sender;
        let _ = std::thread::Builder::new()
            .name("animoe-tray-click".into())
            .spawn(move || {
                while let Ok(event) = TrayIconEvent::receiver().recv() {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if click_sender.send(Event::Show).is_err() {
                            break;
                        }
                    }
                }
            });
    }

    #[cfg(target_os = "macos")]
    let _ = sender;
}

/// The GPUI side: consumes the tray's events and follows the tracker.
struct Tray {
    icon: DesktopTray,
    shown: Shown,
    _events: Task<()>,
}

impl Tray {
    fn new(
        icon: DesktopTray,
        mut receiver: UnboundedReceiver<Event>,
        shown: Shown,
        show: impl Fn(&mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let _events = cx.spawn(async move |this, cx| {
            while let Some(event) = receiver.recv().await {
                if this.upgrade().is_none() {
                    break;
                }
                cx.update(|cx| match event {
                    Event::Show => show(cx),
                    Event::Quit => cx.quit(),
                });
            }
        });
        // The now-playing row follows the tracker: every tick that
        // recognises or loses a file republishes the menu and the tooltip.
        cx.observe(&Tracker::global(cx), |this, _, cx| this.publish(cx))
            .detach();
        Self {
            icon,
            shown,
            _events,
        }
    }

    fn publish(&mut self, cx: &mut Context<Self>) {
        let shown = shown(cx);
        if shown == self.shown {
            return;
        }
        self.icon.show(&shown);
        self.shown = shown;
    }
}

/// The tray's current visible state, from the tracker.
fn shown(cx: &App) -> Shown {
    let tracking = Tracker::global(cx).read(cx).current().cloned();
    Shown {
        now_playing: tracker_status_label(tracking.as_ref()),
    }
}
