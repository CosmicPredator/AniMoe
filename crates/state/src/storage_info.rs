//! Storage facts and the image-cache action the Storage pane shows: where
//! the app keeps its data, how big the databases and the image cache are,
//! and the one destructive action the pane offers.
//!
//! The data directory is handed in at [`init`](crate::init) (the app owns
//! it; the database and the image cache root live inside it), so `state`
//! needs no platform knowledge and no second source for the paths.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use gpui::{App, AppContext as _, Task};
use tracing as log;

use crate::AniListApp;

/// The image cache folder's name inside the data directory. The app's HTTP
/// client installs its disk cache here (see the app's `image_cache_root`).
pub const IMAGE_CACHE_DIR: &str = "images";

/// The database files' names inside the data directory.
pub const STATE_DB: &str = "state.sqlite";
pub const CACHE_DB: &str = "cache.sqlite";

/// The app's data directory.
pub fn data_dir(cx: &App) -> PathBuf {
    AniListApp::global(cx).data_dir.clone()
}

/// The image cache root inside the data directory.
pub fn image_cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(IMAGE_CACHE_DIR)
}

/// The image cache root of the running app.
pub fn image_cache_root(cx: &App) -> PathBuf {
    image_cache_dir(&data_dir(cx))
}

/// The human-readable size of a path's contents, as the pane shows it.
pub fn size_label(bytes: u64) -> String {
    const KIB: f64 = 1024.;
    const MIB: f64 = 1024. * KIB;
    match bytes as f64 {
        under if under < KIB => format!("{under:.0} B"),
        megs if megs < MIB => format!("{:.1} KiB", megs / KIB),
        over => format!("{:.1} MiB", over / MIB),
    }
}

/// The size of one file, or `0` when it does not exist.
pub fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

/// The total size of a directory's regular files, walking it recursively.
/// Symlinks are not followed and an unreadable entry counts as nothing, so
/// a missing or locked folder reads as empty rather than failing the pane.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            total += dir_size(&entry.path());
        } else if metadata.is_file() {
            total += metadata.len();
        }
    }
    total
}

/// Runs [`dir_size`] off the UI thread; the pane awaits the task it returns.
pub fn dir_size_async(path: PathBuf, cx: &App) -> Task<anyhow::Result<u64>> {
    cx.background_spawn(async move { Ok(dir_size(&path)) })
}

/// Empties the image cache: every regular file under the image cache root,
/// leaving the folder itself in place for the HTTP client's disk cache to
/// refill. Runs off the UI thread. What is inside is reconstructible cover
/// and artwork bytes by design (the cache database documents the same rule),
/// so no confirmation beyond the pane's modal is owed.
pub fn clear_image_cache(cx: &App) -> Task<anyhow::Result<u64>> {
    let root = image_cache_root(cx);
    cx.background_spawn(async move { clear_dir(&root) })
}

/// Deletes every regular file under `root`, answering how many went. A file
/// that refuses to go is skipped rather than failing the sweep — a locked
/// file stays until the next clear.
fn clear_dir(root: &Path) -> anyhow::Result<u64> {
    if !root.exists() {
        return Ok(0);
    }
    let mut cleared = 0;
    let entries = std::fs::read_dir(root)
        .with_context(|| format!("reading the image cache at {}", root.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", root.display()))?;
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            cleared += clear_dir(&path).unwrap_or(0);
            let _ = std::fs::remove_dir(&path);
        } else if metadata.is_file() {
            match std::fs::remove_file(&path) {
                Ok(()) => cleared += 1,
                Err(error) => log::warn!("storage: {} stayed: {error}", path.display()),
            }
        }
    }
    Ok(cleared)
}

/// How many files the image cache holds, for the pane's count.
pub fn image_cache_files(root: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(metadata) if metadata.is_file() => 1,
            Ok(metadata) if metadata.is_dir() => image_cache_files(&entry.path()),
            _ => 0,
        })
        .sum()
}
