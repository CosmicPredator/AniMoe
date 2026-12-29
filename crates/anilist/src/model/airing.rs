//! Next-episode airing models.

use serde::{Deserialize, Serialize};

use crate::model::media::Media;

/// The upcoming episode of a releasing anime.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NextAiring {
    pub episode: u32,
    /// Unix timestamp (seconds) of the airing.
    pub airing_at: u64,
    /// Seconds until the episode airs.
    pub countdown_seconds: u64,
}

/// A media entry paired with its airing schedule (used by future calendar
/// views; Phase 1 only populates `Media.next_airing`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AiringEntry {
    pub media: Media,
    pub airing: NextAiring,
}
