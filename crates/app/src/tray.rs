//! The system tray: one StatusNotifierItem on the session bus carrying an
//! icon, a tooltip and the app's smallest menu — the tracker's now-playing
//! line, open the window, quit.
//!
//! Linux is implemented over `ksni`, the same crate and pin Sonora's tray
//! (`tray/sni.rs`) uses; its icon is drawn in code from the theme's primary
//! colours until the app grows a real icon asset. Windows and macOS are
//! structured but not implemented: gpui's own platforms expose no tray, so a
//! later pass needs their native helpers, for which Sonora's
//! `tray/native.rs` is the reference.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::install;

/// Installs the tray. Returns whether the app may keep running once its
/// window closes, which it only does when the desktop has a tray to bring it
/// back from. On platforms without an implementation there is no tray, so
/// the app never lingers.
#[cfg(not(target_os = "linux"))]
pub fn install(_show: impl Fn(&mut gpui::App) + 'static, _cx: &mut gpui::App) -> bool {
    false
}
