//! The Linux tray: a StatusNotifierItem served by `ksni` on its own thread,
//! carrying AniMoe's menu — the tracker's now-playing line, open the window,
//! quit. Playback controls have no equivalent here: the tracker only watches,
//! it never steers.

use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use ksni::blocking::{Handle, TrayMethods as _};
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Category, ToolTip};
use log::warn;
use state::{Tracker, tracker_status_label};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use ui::APP_NAME;

/// The item's id, unique and consistent between sessions, matching the
/// window's app id.
const ID: &str = "animoe";
/// Flatpak writes this file into every sandbox it starts.
const FLATPAK_INFO: &str = "/.flatpak-info";
/// The icon sizes a tray host may draw, each rendered once on first ask.
const SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];

/// What a menu activation asked for.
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
    /// The tracker's line ("mpv · Frieren · EP 5"), `None` when nothing is
    /// being tracked.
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
    // The menu is warm from the first open: the item spawns carrying the
    // state read here, before the tracker has ticked.
    let shown = shown(cx);
    let mut icon = Icon::new(sender, shown.clone());
    if let Err(error) = icon.spawn() {
        warn!("tray: cannot place the tray icon: {error:#}");
        return false;
    }
    // A clean quit: the service is asked to unregister the item. Whether the
    // thread processes it before the process exits is unforced — the bus
    // drops a disconnected client's names on its own.
    let quitting = icon.clone();
    cx.on_app_quit(move |_| {
        quitting.shutdown();
        async {}
    })
    .detach();
    let tray = cx.new(|cx| Tray::new(icon, receiver, shown, show, cx));
    cx.set_global(Installed { _tray: tray });
    true
}

/// The icon handle: the item template while no service is spawned, the
/// service's handle once one is.
#[derive(Clone)]
struct Icon {
    item: Item,
    handle: Option<Handle<Item>>,
}

impl Icon {
    fn new(sender: UnboundedSender<Event>, shown: Shown) -> Self {
        Self {
            item: Item {
                sender,
                pixmap: Arc::default(),
                shown: Some(shown),
            },
            handle: None,
        }
    }

    /// Registers the item on the session bus, served from a thread of its
    /// own. A sandbox cannot own the item's well-known bus name, so a
    /// Flatpak registers under its unique name instead.
    fn spawn(&mut self) -> Result<()> {
        let handle = self
            .item
            .clone()
            .disable_dbus_name(sandboxed())
            .spawn()
            .context("cannot reach the status notifier host")?;
        self.handle = Some(handle);
        Ok(())
    }

    /// Republishes the visible state. A host fetches the menu when it opens
    /// it, so the now-playing row is current at every open; the properties
    /// changed here are what the icon and the tooltip redraw from.
    fn show(&mut self, shown: &Shown) {
        let shown = shown.clone();
        match &self.handle {
            Some(handle) => {
                handle.update(|item| item.shown = Some(shown));
            }
            None => self.item.shown = Some(shown),
        }
    }

    /// Unregisters the item from the bus. The request is sent, not awaited:
    /// on quit the process is leaving anyway, and a hung bus reply must not
    /// hold it.
    fn shutdown(&self) {
        if let Some(handle) = &self.handle {
            drop(handle.shutdown());
        }
    }
}

/// The gpui side: consumes the menu's events and follows the tracker.
struct Tray {
    icon: Icon,
    shown: Shown,
    _events: Task<()>,
}

impl Tray {
    fn new(
        icon: Icon,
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

#[derive(Clone)]
struct Item {
    sender: UnboundedSender<Event>,
    /// The icon in every size a host may draw, rendered once on the tray's
    /// own thread the first time a host asks, so an unshown item draws nothing.
    pixmap: Arc<OnceLock<Vec<ksni::Icon>>>,
    shown: Option<Shown>,
}

impl Item {
    fn send(&self, event: Event) {
        self.sender.send(event).ok();
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        ID.to_owned()
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn title(&self) -> String {
        APP_NAME.to_owned()
    }

    // The item always carries its own pixmaps so it works from an unpacked
    // archive or AppImage where no matching theme icon is installed.
    fn icon_name(&self) -> String {
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixmap.get_or_init(pixmaps).clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: APP_NAME.to_owned(),
            description: self
                .shown
                .as_ref()
                .and_then(|shown| shown.now_playing.clone())
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(Event::Show);
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.send(Event::Show);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let now_playing = self
            .shown
            .as_ref()
            .and_then(|shown| shown.now_playing.clone());
        vec![
            // The informational row: disabled, it reads as a label, not a
            // command. The chip's text, or "Nothing playing" while no player
            // answers, the feature is off or the session is signed out.
            StandardItem {
                label: match now_playing {
                    Some(line) => line,
                    None => "Nothing playing".to_owned(),
                },
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: format!("Open {APP_NAME}"),
                activate: Box::new(|this: &mut Self| this.send(Event::Show)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".to_owned(),
                activate: Box::new(|this: &mut Self| this.send(Event::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// The bundled logo the tray renders at every size a host may ask for.
const TRAY_LOGO: &[u8] = include_bytes!("../../../../assets/icon/dev.animoe-256.png");

/// Renders the bundled logo at each tray size as the ARGB32 pixmaps SNI
/// hosts expect.
fn pixmaps() -> Vec<ksni::Icon> {
    let source = match image::load_from_memory(TRAY_LOGO) {
        Ok(logo) => logo.to_rgba8(),
        Err(error) => {
            warn!("tray: cannot decode the bundled logo: {error}");
            return Vec::new();
        }
    };
    SIZES
        .iter()
        .map(|&size| {
            let scaled =
                image::imageops::resize(&source, size, size, image::imageops::FilterType::Lanczos3);
            let mut data = Vec::with_capacity((size * size * 4) as usize);
            for pixel in scaled.pixels() {
                let [r, g, b, a] = pixel.0;
                data.extend_from_slice(&[a, r, g, b]);
            }
            ksni::Icon {
                width: size as i32,
                height: size as i32,
                data,
            }
        })
        .collect()
}

/// Whether a sandbox cannot own the item's well-known bus name.
fn sandboxed() -> bool {
    std::path::Path::new(FLATPAK_INFO).exists()
}
