//! Cover images and page links of list entries.
//!
//! The cover is fetched through the app's HTTP client, so a cover the disk image
//! cache already holds is read from there rather than from the network. The
//! page link is the media's `siteUrl`, with the public page as a fallback for
//! entries cached before the field was selected.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, bail};
use futures::AsyncReadExt as _;
use gpui::http_client::{AsyncBody, HttpClient, HttpRequestExt as _, RedirectPolicy, Request};
use gpui::{App, AppContext as _, Task};

use crate::{MediaId, MediaListEntry};

const SITE: &str = "https://anilist.co";
const TIMEOUT: Duration = Duration::from_secs(30);
/// The longest title stem a saved file name keeps, in characters.
const STEM_CHARS: usize = 120;

/// The AniList page of an entry's media: its `siteUrl`, or the public page for
/// the media id when the entry carries none.
pub fn site_url(entry: &MediaListEntry) -> String {
    let selected = entry
        .media
        .as_ref()
        .and_then(|media| media.site_url.as_deref())
        .filter(|url| !url.is_empty());
    match selected {
        Some(url) => url.to_owned(),
        None => fallback_site_url(entry.kind, entry.media_id),
    }
}

/// The public page AniList serves for a media id, used when no `siteUrl` came.
fn fallback_site_url(kind: anilist::MediaKind, media_id: MediaId) -> String {
    let segment = match kind {
        anilist::MediaKind::Anime => "anime",
        anilist::MediaKind::Manga => "manga",
    };
    format!("{SITE}/{segment}/{}", media_id.get())
}

/// The address of the largest cover of an entry's media, if it has one.
pub fn cover_url(entry: &MediaListEntry) -> Option<String> {
    entry.media.as_ref()?.cover_url().map(str::to_owned)
}

/// The file name a cover saves under: the title with the characters a file name
/// cannot hold taken out, plus the extension the cover's address names.
pub fn file_name(title: &str, cover: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c.is_control() || "/\\:*?\"<>|".contains(c) {
            true => ' ',
            false => c,
        })
        .collect();
    let spaced = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let stem: String = spaced.chars().take(STEM_CHARS).collect();
    let stem = stem.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let stem = match stem.is_empty() {
        true => "cover",
        false => stem,
    };
    format!("{stem}.{}", extension(cover))
}

/// The extension of a cover's address, or `jpg` when the address names none.
fn extension(cover: &str) -> String {
    let path = cover.split(['?', '#']).next().unwrap_or(cover);
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            ext.to_ascii_lowercase()
        }
        _ => "jpg".to_owned(),
    }
}

/// Downloads the cover at `url` and writes it to `path`. Runs off the UI thread;
/// the task answers with the failure a caller can show.
pub fn save(url: String, path: PathBuf, cx: &App) -> Task<anyhow::Result<()>> {
    let http = cx.http_client();
    cx.background_spawn(async move {
        let bytes = download(http.as_ref(), &url).await?;
        write(&path, &bytes)
    })
}

/// Fetches the bytes of one image, failing on any answer that is not a success.
async fn download(http: &dyn HttpClient, url: &str) -> anyhow::Result<Vec<u8>> {
    let request = Request::get(url)
        .follow_redirects(RedirectPolicy::FollowAll)
        .timeout(TIMEOUT)
        .body(AsyncBody::default())
        .with_context(|| format!("building the request for {url}"))?;
    let mut response = http
        .send(request)
        .await
        .with_context(|| format!("requesting the cover at {url}"))?;
    if !response.status().is_success() {
        bail!("the cover server answered {}", response.status());
    }
    let mut body = Vec::new();
    response
        .body_mut()
        .read_to_end(&mut body)
        .await
        .with_context(|| format!("reading the cover at {url}"))?;
    Ok(body)
}

fn write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    std::fs::write(path, bytes).with_context(|| format!("writing the cover to {}", path.display()))
}
