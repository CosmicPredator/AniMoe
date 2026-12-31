//! The context menu a library entry opens, from a cover card or a table row. One
//! builder serves both, so the entries and what they do cannot drift apart.

#[cfg(not(target_os = "android"))]
use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{App, AsyncApp, ClipboardItem, Entity, SharedString};
use router::{self, Destination, navigate};
use state::MediaListEntry;
use ui::{ActiveTheme as _, Menu, MenuItem};

use crate::chrome::{ToastStack, toasts::ToastRequest};

/// The menu for one library entry, whose title names the file a cover saves to.
/// Details opens the media's own page; the rest save the cover, copy the page
/// link or open it in the browser.
pub(crate) fn library_menu(
    entry: &MediaListEntry,
    title: SharedString,
    toasts: Entity<ToastStack>,
) -> Menu {
    let link = state::site_url(entry);
    let cover = state::cover_url(entry);

    let details = {
        // The wire's kind and the router's kind are two spellings of the
        // same choice; the destination takes the router's.
        let kind = match entry.kind {
            state::MediaKind::Anime => router::MediaKind::Anime,
            state::MediaKind::Manga => router::MediaKind::Manga,
        };
        let media_id = entry.media_id;
        MenuItem::new("library-menu-details", "Details")
            .icon("icons/info.svg")
            .on_click(move |_, _, cx| {
                navigate(
                    Destination::Media(kind, media_id.get().to_string().into()),
                    cx,
                );
            })
    };
    let save = {
        let toasts = toasts.clone();
        MenuItem::new("library-menu-save-cover", "Save Cover Image")
            .icon("icons/download.svg")
            .when(cover.is_none(), |item| item.disabled())
            .on_click(move |_, _, cx| {
                if let Some(cover) = cover.clone() {
                    save_cover(cover, title.clone(), toasts.clone(), cx);
                }
            })
    };
    let copy = {
        let link = link.clone();
        MenuItem::new("library-menu-copy-link", "Copy Link")
            .icon("icons/copy.svg")
            .on_click(move |_, _, cx| {
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    ClipboardItem::new_string(link.clone()),
                );
                toasts.update(cx, |stack, cx| {
                    stack.push(
                        ToastRequest::new("Link copied")
                            .icon(icons::path("icons/circle-check.svg")),
                        cx,
                    );
                });
            })
    };
    let open = MenuItem::new("library-menu-open-browser", "Open in Browser")
        .icon("icons/external-link.svg")
        .on_click(move |_, _, cx| cx.open_url(&link));

    Menu::new("library-context-menu").items([details, save, copy, open])
}

/// Asks where to keep the cover, then downloads it there. A cancelled dialog
/// does nothing; a failed download or write toasts the reason.
#[cfg(target_os = "android")]
fn save_cover(cover: String, title: SharedString, toasts: Entity<ToastStack>, cx: &mut App) {
    let file = state::file_name(&title, &cover);
    let temp_dir = state::AniListApp::global(cx).data_dir.join("cover-export");
    if let Err(error) = std::fs::create_dir_all(&temp_dir) {
        let reason = error.to_string();
        log::warn!("the library could not save a cover: {reason}");
        toasts.update(cx, |stack, cx| {
            stack.push(
                ToastRequest::new("The cover did not save")
                    .detail(reason)
                    .icon(icons::path("icons/circle-alert.svg"))
                    .tint(cx.theme().status_error),
                cx,
            );
        });
        return;
    }
    let path = temp_dir.join(&file);
    cx.spawn(async move |cx| {
        let saved = cx
            .update(|cx| state::save_cover(cover, path.clone(), cx))
            .await;
        if let Err(error) = saved {
            report(&toasts, format!("{error:#}"), cx);
            return;
        }
        let exported = cx
            .background_executor()
            .spawn(async move {
                let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
                let _ = std::fs::remove_file(&path);
                let mime = match file.rsplit('.').next().unwrap_or_default() {
                    "png" => "image/png",
                    "webp" => "image/webp",
                    _ => "image/jpeg",
                };
                gpui_mobile::android::jni::save_image_to_gallery(&file, mime, &bytes).map(|_| ())
            })
            .await;
        if let Err(reason) = exported {
            report(&toasts, reason, cx);
        }
    })
    .detach();
}

/// Asks where to keep the cover, then downloads it there. A cancelled dialog
/// does nothing; a failed download or write toasts the reason.
#[cfg(not(target_os = "android"))]
fn save_cover(cover: String, title: SharedString, toasts: Entity<ToastStack>, cx: &mut App) {
    let directory = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let suggested = state::file_name(&title, &cover);
    let picked = cx.prompt_for_new_path(&directory, Some(&suggested));
    cx.spawn(async move |cx| {
        let path = match picked.await {
            Ok(Ok(Some(path))) => path,
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(error)) => {
                report(&toasts, format!("{error:#}"), cx);
                return;
            }
        };
        let saved = cx.update(|cx| state::save_cover(cover, path, cx)).await;
        if let Err(error) = saved {
            report(&toasts, format!("{error:#}"), cx);
        }
    })
    .detach();
}

/// Shows the failed cover save as a toast, with the reason under it.
fn report(toasts: &Entity<ToastStack>, reason: String, cx: &mut AsyncApp) {
    log::warn!("the library could not save a cover: {reason}");
    cx.update(|cx| {
        toasts.update(cx, |stack, cx| {
            stack.push(
                ToastRequest::new("The cover did not save")
                    .detail(reason)
                    .icon(icons::path("icons/circle-alert.svg"))
                    .tint(cx.theme().status_error),
                cx,
            );
        });
    });
}
