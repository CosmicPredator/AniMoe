//! Foreground-window probe for the playback tracker.
//!
//! The tracker reads the active window's title and owning app once per tick
//! and matches the title against the anime library. Windows uses Win32, and
//! Linux tries the Wayland `wlr-foreign-toplevel-management` protocol (for
//! compositors that expose it) and X11 (both native X11 and XWayland
//! windows) depending on the session.

/// One foreground window's identifying fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowSample {
    pub title: String,
    pub app: String,
    pub pid: Option<u32>,
}

pub(crate) fn foreground_window() -> Option<WindowSample> {
    platform::foreground_window()
}

#[cfg(target_os = "windows")]
mod platform {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    };

    use super::WindowSample;

    pub(super) fn foreground_window() -> Option<WindowSample> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let written = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if written <= 0 {
            return None;
        }
        let title = String::from_utf16_lossy(&buf[..written as usize])
            .trim()
            .to_owned();
        if title.is_empty() {
            return None;
        }
        Some(WindowSample {
            title,
            app: process_name(pid).unwrap_or_else(|| "Windows app".to_owned()),
            pid: Some(pid),
        })
    }

    fn process_name(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut size = 512u32;
            let mut buf = vec![0u16; size as usize];
            let ok =
                QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size);
            CloseHandle(handle);
            if ok == 0 || size == 0 {
                return None;
            }
            let path = OsString::from_wide(&buf[..size as usize])
                .to_string_lossy()
                .into_owned();
            let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
            let name = file.trim_end_matches(".exe");
            (!name.is_empty()).then(|| name.to_owned())
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::WindowSample;

    pub(super) fn foreground_window() -> Option<WindowSample> {
        let wayland_session = std::env::var_os("WAYLAND_DISPLAY").is_some();
        // Under a wlroots-style Wayland compositor the foreign-toplevel
        // protocol reports every native and XWayland window's active state,
        // so prefer it when the session advertises one.
        if wayland_session && let Some(sample) = wayland_foreground() {
            return Some(sample);
        }
        if let Some(sample) = x11_foreground() {
            return Some(sample);
        }
        if !wayland_session {
            return None;
        }
        wayland_foreground()
    }

    fn x11_foreground() -> Option<WindowSample> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

        let (conn, screen) = x11rb::rust_connection::RustConnection::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let intern = |name: &[u8]| -> Option<u32> {
            conn.intern_atom(false, name)
                .ok()?
                .reply()
                .ok()
                .map(|reply| reply.atom)
        };
        let active = intern(b"_NET_ACTIVE_WINDOW")?;
        let net_wm_name = intern(b"_NET_WM_NAME")?;
        let net_wm_pid = intern(b"_NET_WM_PID")?;

        let window = conn
            .get_property(false, root, active, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()?;
        if window == 0 {
            return None;
        }
        let pid = conn
            .get_property(false, window, net_wm_pid, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().and_then(|mut values| values.next()));
        if pid == Some(std::process::id()) {
            return None;
        }

        let read_text = |property: u32, kind: AtomEnum| -> Option<String> {
            let reply = conn
                .get_property(false, window, property, kind, 0, 2048)
                .ok()?
                .reply()
                .ok()?;
            let text = String::from_utf8_lossy(&reply.value).trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        let title = read_text(net_wm_name, AtomEnum::ANY)
            .or_else(|| read_text(AtomEnum::WM_NAME.into(), AtomEnum::STRING))?;

        let app = conn
            .get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| {
                reply
                    .value
                    .split(|byte| *byte == 0)
                    .filter(|part| !part.is_empty())
                    .map(|part| String::from_utf8_lossy(part).trim().to_owned())
                    .next_back()
            })
            .filter(|app| !app.is_empty())
            .unwrap_or_else(|| "X11 app".to_owned());

        Some(WindowSample { title, app, pid })
    }

    fn wayland_foreground() -> Option<WindowSample> {
        use std::collections::HashMap;

        use wayland_client::backend::ObjectId;
        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::wl_registry;
        use wayland_client::{Connection, Dispatch, Proxy as _, QueueHandle};
        use wayland_protocols_wlr::foreign_toplevel::v1::client::{
            zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
            zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
        };

        #[derive(Default)]
        struct Toplevel {
            title: Option<String>,
            app_id: Option<String>,
            activated: bool,
        }

        #[derive(Default)]
        struct WaylandState {
            toplevels: HashMap<ObjectId, Toplevel>,
            finished: bool,
        }

        impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WaylandState {
            fn event(
                _state: &mut Self,
                _proxy: &wl_registry::WlRegistry,
                _event: wl_registry::Event,
                _data: &GlobalListContents,
                _conn: &Connection,
                _qh: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for WaylandState {
            fn event(
                state: &mut Self,
                _proxy: &ZwlrForeignToplevelManagerV1,
                event: zwlr_foreign_toplevel_manager_v1::Event,
                _data: &(),
                _conn: &Connection,
                _qh: &QueueHandle<Self>,
            ) {
                match event {
                    zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } => {
                        state.toplevels.insert(toplevel.id(), Toplevel::default());
                    }
                    zwlr_foreign_toplevel_manager_v1::Event::Finished => state.finished = true,
                    _ => {}
                }
            }
        }

        impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for WaylandState {
            fn event(
                state: &mut Self,
                proxy: &ZwlrForeignToplevelHandleV1,
                event: zwlr_foreign_toplevel_handle_v1::Event,
                _data: &(),
                _conn: &Connection,
                _qh: &QueueHandle<Self>,
            ) {
                let id = proxy.id();
                match event {
                    zwlr_foreign_toplevel_handle_v1::Event::Title { title } => {
                        if let Some(info) = state.toplevels.get_mut(&id) {
                            info.title = Some(title);
                        }
                    }
                    zwlr_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                        if let Some(info) = state.toplevels.get_mut(&id) {
                            info.app_id = Some(app_id);
                        }
                    }
                    zwlr_foreign_toplevel_handle_v1::Event::State { state: raw } => {
                        // The protocol sends a native-endian array of the
                        // state enum's `u32` values; 2 is `activated`.
                        let activated = raw
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .any(|chunk| u32::from_ne_bytes(*chunk) == 2);
                        if let Some(info) = state.toplevels.get_mut(&id) {
                            info.activated = activated;
                        }
                    }
                    zwlr_foreign_toplevel_handle_v1::Event::Closed => {
                        state.toplevels.remove(&id);
                    }
                    _ => {}
                }
            }
        }

        let conn = Connection::connect_to_env().ok()?;
        let (globals, mut event_queue) = registry_queue_init::<WaylandState>(&conn).ok()?;
        let qh = event_queue.handle();
        let _manager: ZwlrForeignToplevelManagerV1 = globals.bind(&qh, 1..=3, ()).ok()?;
        let mut state = WaylandState::default();
        // First roundtrip receives the existing toplevel handles; the next
        // ones receive their titles, app ids and activated state.
        for _ in 0..3 {
            event_queue.roundtrip(&mut state).ok()?;
            if state.finished {
                return None;
            }
        }
        let active = state.toplevels.values().find(|info| {
            info.activated
                && info
                    .title
                    .as_deref()
                    .is_some_and(|title| !title.trim().is_empty())
        })?;
        let title = active.title.clone()?.trim().to_owned();
        let app = active
            .app_id
            .clone()
            .filter(|app| !app.trim().is_empty())
            .unwrap_or_else(|| "Wayland app".to_owned());
        Some(WindowSample {
            title,
            app,
            pid: None,
        })
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod platform {
    use super::WindowSample;

    pub(super) fn foreground_window() -> Option<WindowSample> {
        None
    }
}
