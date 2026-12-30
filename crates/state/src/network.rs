//! Whole-app network state: one offline answer for the whole app rather than
//! one per screen. Follows the reference network-state design, minus the probe
//! daemon — Phase 1 recovers at the next successful call instead.

use gpui::{App, Entity, EventEmitter, Global};
use tracing as log;

use crate::AniListApp;
use anilist::error::ApiError;

/// Raised when the network came back, so a screen that gave up can load again.
pub struct Reconnected;

/// Whether an error means the connection is gone. Only transport-level
/// failures put the app offline; anything the API refused leaves it alone.
pub fn connectivity_loss(error: &ApiError) -> bool {
    error.is_connectivity()
}

/// Whether the app can reach the network. It goes offline on the first
/// failure that reads as a lost connection and comes back when something
/// reaches the network, which then raises [`Reconnected`].
pub struct Network {
    lost: bool,
}

impl Global for Network {}

impl EventEmitter<Reconnected> for Network {}

impl Network {
    pub fn new(_cx: &App) -> Self {
        Self { lost: false }
    }

    pub fn global(cx: &App) -> Entity<Self> {
        AniListApp::global(cx).network.clone()
    }

    /// Whether the connection is currently believed gone.
    pub fn lost(cx: &App) -> bool {
        cx.try_global::<AniListApp>()
            .map(|app| app.network.read(cx).lost)
            .unwrap_or(false)
    }

    /// Notes a failed call. Only a reason that reads as a lost connection
    /// puts the app offline; anything the API refused leaves it alone.
    pub fn failed(error: &ApiError, cx: &mut App) {
        if !connectivity_loss(error) {
            return;
        }
        Self::failed_reason(&error.to_string(), cx);
    }

    /// Notes a failed call by reason string. Connectivity errors carry the
    /// classification themselves; a string is accepted because callers that
    /// already flattened the error lose its shape.
    pub fn failed_reason(reason: &str, cx: &mut App) {
        let Some(network) = cx.try_global::<AniListApp>().map(|app| app.network.clone()) else {
            return;
        };
        network.update(cx, |this, cx| {
            if this.lost {
                return;
            }
            log::warn!("network: the connection is gone: {reason}");
            this.lost = true;
            cx.notify();
        });
    }

    /// Notes that something reached the network, which is the quickest way
    /// back online. The first recovery emits [`Reconnected`]; further ones
    /// are silent.
    pub fn reached(cx: &mut App) {
        let Some(network) = cx.try_global::<AniListApp>().map(|app| app.network.clone()) else {
            return;
        };
        network.update(cx, |this, cx| {
            if !this.lost {
                return;
            }
            log::info!("network: the connection is back");
            this.lost = false;
            cx.notify();
            cx.emit(Reconnected);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The classifier decides what puts the app offline. Transport-level
    /// failures do; anything the API refused does not.
    #[test]
    fn connectivity_classification() {
        assert!(connectivity_loss(&ApiError::Timeout));
        assert!(connectivity_loss(&ApiError::Network(
            "dns lookup failed".into()
        )));
        assert!(!connectivity_loss(&ApiError::Auth));
        assert!(!connectivity_loss(&ApiError::Http {
            status: 500,
            body: None,
        }));
        assert!(!connectivity_loss(&ApiError::Http {
            status: 403,
            body: None,
        }));
        assert!(!connectivity_loss(&ApiError::Graphql {
            status: None,
            errors: vec![],
        }));
        assert!(!connectivity_loss(&ApiError::RateLimited {
            retry_after: Duration::from_secs(1),
        }));
    }
}
