//! The Linux tray: a StatusNotifierItem served by `ksni` on its own thread,
//! the shape of Sonora's `tray/sni.rs` translated to AniMoe's menu — the
//! tracker's now-playing line, open the window, quit. Music-player controls
//! have no equivalent here: the tracker only watches, it never steers.

use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use ksni::blocking::{Handle, TrayMethods as _};
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Category, ToolTip};
use log::warn;
use state::{Tracker, tracker_status_label};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use ui::{APP_NAME, ActiveTheme as _};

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
    let colors = Glyph {
        primary: channel(cx.theme().primary),
        foreground: channel(cx.theme().primary_foreground),
    };
    let Some(mut icon) = Icon::new(sender, shown.clone(), colors) else {
        return false;
    };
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
    fn new(sender: UnboundedSender<Event>, shown: Shown, colors: Glyph) -> Option<Self> {
        Some(Self {
            item: Item {
                sender,
                colors,
                pixmap: Arc::default(),
                shown: Some(shown),
            },
            handle: None,
        })
    }

    /// Registers the item on the session bus, served from a thread of its
    /// own. A sandbox cannot own the item's well-known bus name, so a
    /// Flatpak registers under its unique name instead (Sonora's rationale).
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
    /// The icon in every size a host may draw, drawn once on the tray's own
    /// thread the first time a host asks, so an unshown item draws nothing.
    pixmap: Arc<OnceLock<Vec<ksni::Icon>>>,
    /// The colours the icon is drawn in, captured from the theme at install.
    colors: Glyph,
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

    // The app has no installed icon a host's theme could resolve yet, so the
    // item carries only its pixmap.
    fn icon_name(&self) -> String {
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let colors = self.colors;
        self.pixmap
            .get_or_init(|| SIZES.iter().map(|&size| glyph(size, &colors)).collect())
            .clone()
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

/// The theme colours the icon is drawn in, as straight-alpha sRGB.
#[derive(Clone, Copy)]
struct Glyph {
    primary: [u8; 3],
    foreground: [u8; 3],
}

/// One theme colour as sRGB bytes.
fn channel(hsla: gpui::Hsla) -> [u8; 3] {
    let rgba = gpui::Rgba::from(hsla);
    let byte = |value: f32| (value * 255.).round().clamp(0., 255.) as u8;
    [byte(rgba.r), byte(rgba.g), byte(rgba.b)]
}

/// The icon a host draws while the app has no real one: a rounded square in
/// the theme's primary wearing the theme's foreground play wedge. Drawn
/// straight into ARGB32 pixels, no image library involved; swapped for the
/// bundled app icon once one exists.
fn glyph(size: u32, colors: &Glyph) -> ksni::Icon {
    let half = size as f32 / 2.;
    let radius = half * 0.42;

    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // Sample at the pixel's centre, coordinates from the middle.
            let px = x as f32 + 0.5 - half;
            let py = y as f32 + 0.5 - half;

            // A rounded square's signed distance: the corner arc's distance
            // outside, the axis slabs' inside.
            let qx = px.abs() - (half - radius);
            let qy = py.abs() - (half - radius);
            let square = qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - radius;
            let cover = (0.5 - square).clamp(0., 1.);

            let wedge = wedge_coverage((px, py), size as f32);
            let [r, g, b] = over(colors.foreground, colors.primary, wedge);
            data.push((cover * 255.).round() as u8);
            data.push(r);
            data.push(g);
            data.push(b);
        }
    }
    ksni::Icon {
        width: size as i32,
        height: size as i32,
        data,
    }
}

/// Coverage of the play wedge for one pixel: the point's signed distance to
/// each edge half-plane (negative inside), softened over a pixel, the
/// intersection taken as the minimum. The wedge, as fractions of the icon
/// size, is wound clockwise in screen order (y grows downward), which puts
/// the inside on the negative side of every edge.
fn wedge_coverage(point: (f32, f32), size: f32) -> f32 {
    const PLAY: [(f32, f32); 3] = [(-0.14, -0.20), (-0.14, 0.20), (0.24, 0.)];
    let mut coverage: f32 = 1.;
    for i in 0..3 {
        let a = (PLAY[i].0 * size, PLAY[i].1 * size);
        let b = (PLAY[(i + 1) % 3].0 * size, PLAY[(i + 1) % 3].1 * size);
        let edge = (b.0 - a.0, b.1 - a.1);
        let len = edge.0.hypot(edge.1);
        if len == 0. {
            continue;
        }
        let distance = (edge.0 * (point.1 - a.1) - edge.1 * (point.0 - a.0)) / len;
        coverage = coverage.min((0.5 - distance).clamp(0., 1.));
    }
    coverage
}

/// Foreground over background at coverage `w`, straight alpha.
fn over(fg: [u8; 3], bg: [u8; 3], w: f32) -> [u8; 3] {
    let mix = |f: u8, b: u8| (f as f32 * w + b as f32 * (1. - w)).round() as u8;
    [mix(fg[0], bg[0]), mix(fg[1], bg[1]), mix(fg[2], bg[2])]
}

/// Whether a sandbox cannot own the item's well-known bus name.
fn sandboxed() -> bool {
    std::path::Path::new(FLATPAK_INFO).exists()
}
