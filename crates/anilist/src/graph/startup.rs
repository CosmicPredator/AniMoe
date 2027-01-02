//! Wire structs for the combined startup query. Each aliased block reuses the
//! same block type its standalone query parses.

use serde::Deserialize;

use crate::graph::activity::WireActivityPageBlock;
use crate::graph::list::WireCollection;
use crate::graph::media::WireMediaPageBlock;
use crate::graph::notify::WireNotificationPageBlock;
use crate::graph::user::WireUser;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStartupResponse {
    #[serde(rename = "Viewer", default)]
    pub viewer: Option<WireUser>,
    #[serde(rename = "animeCollection", default)]
    pub anime_collection: Option<WireCollection>,
    #[serde(rename = "mangaCollection", default)]
    pub manga_collection: Option<WireCollection>,
    #[serde(rename = "trendingAnime", default)]
    pub trending_anime: Option<WireMediaPageBlock>,
    #[serde(rename = "trendingManga", default)]
    pub trending_manga: Option<WireMediaPageBlock>,
    #[serde(rename = "notificationsPage", default)]
    pub notifications: Option<WireNotificationPageBlock>,
    #[serde(rename = "activityPage", default)]
    pub activity: Option<WireActivityPageBlock>,
}
