//! The system tray: an icon, a tooltip and the app's smallest menu — the
//! tracker's now-playing line, open the window, quit.
//!
//! Linux is implemented over `ksni` as a StatusNotifierItem; Windows and
//! macOS use `tray-icon` with a native menu. Every platform carries the
//! bundled AniMoe logo.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::install;

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod desktop;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub use desktop::install;

/// Installs the tray. Returns whether the app may keep running once its
/// window closes, which it only does when the desktop has a tray to bring it
/// back from. On platforms without an implementation there is no tray, so
/// the app never lingers.
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn install(_show: impl Fn(&mut gpui::App) + 'static, _cx: &mut gpui::App) -> bool {
    false
}
