//! AniList OAuth credentials template.
//!
//! Copy this file to `credential.rs` in the same folder
//! (`crates/app/src/credential.rs`) and replace the three placeholder values
//! with your own. The app's `build.rs` panics before compiling when
//! `credential.rs` is missing or still holds placeholders (including the dev
//! placeholders shipped in the local file), so the build stops until real
//! values are filled in.
//!
//! Get the values from AniList's developer settings
//! (<https://anilist.co/settings/developer>): open your AniList application,
//! copy its client id and client secret, and register the redirect URI you
//! intend to use. The redirect URI must match the one sent in the authorize
//! request byte-for-byte; `http://localhost:2013/callback` is the app's
//! fixed loopback relay.
//!
//! Keep `credential.rs` private: it is compiled into the app and should not
//! be committed when it holds real credentials.

/// Your AniList application's client id, from AniList developer settings.
pub const CLIENT_ID: &str = "YOUR_CLIENT_ID";

/// Your AniList application's client secret, from AniList developer settings.
/// The app keeps it in memory only (never persisted or logged).
pub const CLIENT_SECRET: &str = "YOUR_CLIENT_SECRET";

/// The redirect URI registered for your AniList application, byte-for-byte
/// (the fixed loopback relay expects `http://localhost:2013/callback`).
pub const REDIRECT_URI: &str = "YOUR_REDIRECT_URI";
