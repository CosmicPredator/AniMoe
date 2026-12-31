//! Shared compatibility layer for the headless screenshot harnesses.
//!
//! GPUI replaced `HeadlessAppContext` with `TestAppContext` plus a headless
//! renderer factory and `open_headless_window`. This wrapper keeps the older
//! harness ergonomics (an owned app context that opens windows, captures RGBA
//! frames and advances virtual time) on top of the current test APIs.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, AssetSource, BgraImage, Entity, Pixels,
    PlatformHeadlessRenderer, PlatformTextSystem, Render, Size, TestAppContext,
    TestBackgroundExecutorExt as _, TextSystem, Window, WindowHandle,
};
use image::RgbaImage;

pub struct HeadlessAppContext {
    cx: TestAppContext,
}

impl HeadlessAppContext {
    pub fn with_platform(
        platform_text_system: Arc<dyn PlatformTextSystem>,
        asset_source: Arc<dyn AssetSource>,
        renderer_factory: impl Fn() -> gpui::Result<Option<Box<dyn PlatformHeadlessRenderer>>> + 'static,
    ) -> Self {
        let cx = TestAppContext::builder()
            .with_text_system(platform_text_system)
            .with_assets(asset_source)
            .with_renderer_factory(renderer_factory)
            .build();
        Self { cx }
    }

    pub fn open_window<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        build_root: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
    ) -> Result<WindowHandle<V>, String> {
        self.cx
            .open_headless_window(size, build_root)
            .map_err(|error| format!("{error:#}"))
    }

    pub fn run_until_parked(&self) {
        // Newer GPUI splits task draining from display ticks; old harnesses
        // expect `run_until_parked` to deliver a frame as well.
        self.cx.run_until_parked_with_frame();
    }

    /// Drains ready tasks without delivering a display frame.
    pub fn run_tasks(&self) {
        self.cx.run_until_parked();
    }

    pub fn simulate_window_scale_factor_change(
        &mut self,
        window: AnyWindowHandle,
        scale_factor: f32,
    ) {
        if let Some(window) = self.cx.platform().window(window) {
            window.simulate_scale_factor_change(scale_factor);
        }
    }

    pub fn advance_clock(&self, duration: Duration) {
        self.cx.background_executor().advance_clock(duration);
    }

    pub fn update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        self.cx.update(f)
    }

    pub fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        self.cx.read(f)
    }

    pub fn update_window<R>(
        &mut self,
        window: AnyWindowHandle,
        f: impl FnOnce(AnyView, &mut Window, &mut App) -> R,
    ) -> Result<R, String> {
        self.cx
            .update_window(window, f)
            .map_err(|error| format!("{error:#}"))
    }

    pub fn capture_screenshot(&mut self, window: AnyWindowHandle) -> Result<RgbaImage, String> {
        let frame = self
            .cx
            .capture_screenshot(window)
            .map_err(|error| format!("{error:#}"))?;
        bgra_to_rgba(frame)
    }

    pub fn text_system(&self) -> &Arc<TextSystem> {
        self.cx.text_system()
    }
}

impl Drop for HeadlessAppContext {
    fn drop(&mut self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

/// Pins the appearance still/motion setting before the shell boots, since the
/// default System setting would otherwise probe the host portal asynchronously.
pub fn pin_motion(cx: &mut App, still: bool) {
    let store = state::AppearanceStore::global(cx);
    store.update(cx, |store, cx| {
        let mut prefs = store.prefs().clone();
        prefs.stillness = if still {
            state::AppearanceStillness::Always
        } else {
            state::AppearanceStillness::Never
        };
        store.set(prefs, cx);
    });
}

fn bgra_to_rgba(frame: BgraImage) -> Result<RgbaImage, String> {
    let size = frame.size();
    let (width, height) = (u32::from(size.width), u32::from(size.height));
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for pixel in frame.pixels() {
        let [blue, green, red, alpha] = *pixel;
        rgba.extend_from_slice(&[red, green, blue, alpha]);
    }
    RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| format!("captured frame has an invalid {width}x{height} buffer"))
}
