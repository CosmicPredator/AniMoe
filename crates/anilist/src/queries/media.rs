//! Media queries: search, trending, popular, seasonal, details, airing.

use serde::Serialize;

use crate::model::media::{MediaKind, MediaSeason};

/// Shared `MediaCard` fragment text; inlined verbatim at the top of each
/// document below (kept in sync with the verified contract).
///
/// The details query sorts characters by role first (`ROLE, RELEVANCE`) so
/// the page groups mains ahead of supporting, and asks for both the Japanese
/// (`language: JAPANESE`) and English (`language: ENGLISH`,
/// `englishVoiceActors`) voice actors the Characters tab can toggle between.
pub(crate) const SEARCH: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query Search($search: String!, $type: MediaType, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    media(search: $search, type: $type, sort: [SEARCH_MATCH]) {
      ...MediaCard
    }
  }
}";

pub(crate) const TRENDING: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query Trending($type: MediaType!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    media(type: $type, sort: [TRENDING_DESC]) { ...MediaCard }
  }
}";

pub(crate) const POPULAR: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query Popular($type: MediaType!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    media(type: $type, sort: [POPULARITY_DESC]) { ...MediaCard }
  }
}";

pub(crate) const SEASONAL: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query Seasonal($season: MediaSeason!, $seasonYear: Int!, $type: MediaType!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    media(season: $season, seasonYear: $seasonYear, type: $type, sort: [POPULARITY_DESC]) {
      ...MediaCard
    }
  }
}";

/// What comes next: `status: NOT_YET_RELEASED` ordered by popularity.
/// `season`/`seasonYear` are optional variables — anime's shelf scopes them
/// to the next season, manga (which has no season calendar) leaves them out.
pub(crate) const UPCOMING: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query Upcoming($season: MediaSeason, $seasonYear: Int, $type: MediaType!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    media(season: $season, seasonYear: $seasonYear, type: $type, status: NOT_YET_RELEASED, sort: [POPULARITY_DESC]) {
      ...MediaCard
    }
  }
}";

pub(crate) const TOP_RATED: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query TopRated($type: MediaType!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    media(type: $type, sort: [SCORE_DESC]) { ...MediaCard }
  }
}";

pub(crate) const MEDIA_DETAILS: &str = "fragment MediaCard on Media {
  id
  type
  format
  status
  title { romaji english native userPreferred }
  coverImage { extraLarge large medium color }
  bannerImage
  averageScore
  meanScore
  popularity
  favourites
  genres
  season
  seasonYear
  episodes
  chapters
  volumes
  duration
  isAdult
  siteUrl
}
query MediaDetails($id: Int!) {
  Media(id: $id) {
    ...MediaCard
    description(asHtml: true)
    source
    countryOfOrigin
    isLicensed
    tags {
      id
      name
      description
      category
      rank
      isGeneralSpoiler
      isMediaSpoiler
      isAdult
    }
    relations {
      edges {
        relationType
        node { ...MediaCard }
      }
    }
    trailer {
      id
      site
    }
    externalLinks {
      id
      site
      url
    }
    characters(page: 1, perPage: 24, sort: [ROLE, RELEVANCE]) {
      edges {
        role
        node {
          id
          name { full native userPreferred }
          image { large medium }
        }
        voiceActors(language: JAPANESE) {
          id
          name { full native userPreferred }
          image { large medium }
        }
        englishVoiceActors: voiceActors(language: ENGLISH) {
          id
          name { full native userPreferred }
          image { large medium }
        }
      }
    }
    staff(page: 1, perPage: 8, sort: [RELEVANCE, ID]) {
      edges {
        role
        node {
          id
          name { full native userPreferred }
          image { large medium }
        }
      }
    }
    studios {
      edges {
        isMain
        node { id name }
      }
    }
    nextAiringEpisode {
      id
      airingAt
      timeUntilAiring
      episode
      mediaId
    }
    synonyms
    reviews(perPage: 8, sort: [ID_DESC]) {
      nodes {
        id
        summary
        body(asHtml: false)
        score
        user { id name avatar { large medium } }
        createdAt
        siteUrl
      }
    }
    stats {
      scoreDistribution { score amount }
      statusDistribution { status amount }
    }
  }
}";

/// One full review by its own id for `ReviewOps::review`. Verified against
/// docs.anilist.co: the `Review` object carries `id`, `summary`, `body`
/// (`asHtml`), `score`, `siteUrl`, `createdAt`, `user` and `media`; it has no
/// like count field (likes live on activities, not reviews).
pub(crate) const REVIEW_PAGE: &str = "query ReviewPage($id: Int!) {
  Review(id: $id) {
    id
    summary
    body(asHtml: false)
    score
    user { id name avatar { large medium } }
    media {
      id
      type
      title { userPreferred romaji english }
      coverImage { medium }
    }
    createdAt
    siteUrl
  }
}";

/// Minimal airing query for `MediaOps::airing`.
pub(crate) const AIRING: &str = "query Airing($id: Int!) {
  Media(id: $id) {
    nextAiringEpisode {
      id
      airingAt
      timeUntilAiring
      episode
      mediaId
    }
  }
}";

/// Just enough of each media for a markdown media-link card. `Page.media`
/// takes `id_in: [Int]` (verified against the reference docs), so every link
/// in a document resolves in one request; omitting `type` lets anime and
/// manga ids ride in the same page (AniList media ids are site-wide).
pub(crate) const MEDIA_PREVIEWS: &str = "query MediaPreviews($ids: [Int]) {
  Page(page: 1, perPage: 50) {
    media(id_in: $ids) {
      id
      type
      format
      status
      title { userPreferred romaji english }
      coverImage { medium }
      episodes
      chapters
    }
  }
}";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchVariables {
    pub search: String,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    pub page: i32,
    pub per_page: i32,
}

impl SearchVariables {
    pub(crate) fn new(
        search: String,
        kind: Option<MediaKind>,
        page: crate::model::paging::Page,
    ) -> Self {
        Self {
            search,
            kind: kind.map(MediaKind::wire_name),
            page: page.page as i32,
            per_page: page.per_page as i32,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TypedPageVariables {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub page: i32,
    pub per_page: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SeasonalVariables {
    pub season: &'static str,
    #[serde(rename = "seasonYear")]
    pub season_year: i32,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub page: i32,
    pub per_page: i32,
}

/// `Upcoming`'s variables. `season`/`seasonYear` are `None` where the shelf
/// does not scope to a season (manga), which the query leaves unset.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpcomingVariables {
    pub season: Option<&'static str>,
    #[serde(rename = "seasonYear")]
    pub season_year: Option<i32>,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub page: i32,
    pub per_page: i32,
}

#[derive(Debug, Serialize)]
pub(crate) struct IdVariables {
    pub id: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct PreviewVariables {
    pub ids: Vec<i64>,
}

/// Season enum literal for variables; `Unknown` callers never reach the API
/// (details/seasonal are built from explicit seasons).
pub(crate) fn season_name(season: MediaSeason) -> &'static str {
    season.wire_name()
}
