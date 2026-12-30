//! Media queries: search, trending, popular, seasonal, details, airing.

use serde::Serialize;

use crate::model::media::{MediaAdvancedQuery, MediaKind, MediaSeason};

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

/// Advanced Explore search with the full verified `Page.media` filter
/// argument set (introspected live against graphql.anilist.co). `search`,
/// `type` and every filter argument are nullable so the client can omit the
/// variables that are unset; `$page`/`$perPage` are the only required ones.
pub(crate) const MEDIA_ADVANCED: &str = "fragment MediaCard on Media {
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
query MediaAdvanced(
  $search: String,
  $type: MediaType,
  $sort: [MediaSort],
  $format_in: [MediaFormat],
  $status_in: [MediaStatus],
  $season: MediaSeason,
  $seasonYear: Int,
  $startDate_greater: FuzzyDateInt,
  $startDate_lesser: FuzzyDateInt,
  $endDate_greater: FuzzyDateInt,
  $endDate_lesser: FuzzyDateInt,
  $genre_in: [String],
  $genre_not_in: [String],
  $tag_in: [String],
  $tag_not_in: [String],
  $minimumTagRank: Int,
  $tagCategory_in: [String],
  $countryOfOrigin_in: [CountryCode],
  $source_in: [MediaSource],
  $episodes_greater: Int,
  $episodes_lesser: Int,
  $duration_greater: Int,
  $duration_lesser: Int,
  $chapters_greater: Int,
  $chapters_lesser: Int,
  $volumes_greater: Int,
  $volumes_lesser: Int,
  $averageScore_greater: Int,
  $averageScore_lesser: Int,
  $weightedScore_greater: Int,
  $weightedScore_lesser: Int,
  $popularity_greater: Int,
  $popularity_lesser: Int,
  $isAdult: Boolean,
  $isLicensed: Boolean,
  $onList: Boolean,
  $page: Int!,
  $perPage: Int!
) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    media(
      search: $search,
      type: $type,
      sort: $sort,
      format_in: $format_in,
      status_in: $status_in,
      season: $season,
      seasonYear: $seasonYear,
      startDate_greater: $startDate_greater,
      startDate_lesser: $startDate_lesser,
      endDate_greater: $endDate_greater,
      endDate_lesser: $endDate_lesser,
      genre_in: $genre_in,
      genre_not_in: $genre_not_in,
      tag_in: $tag_in,
      tag_not_in: $tag_not_in,
      minimumTagRank: $minimumTagRank,
      tagCategory_in: $tagCategory_in,
      countryOfOrigin_in: $countryOfOrigin_in,
      source_in: $source_in,
      episodes_greater: $episodes_greater,
      episodes_lesser: $episodes_lesser,
      duration_greater: $duration_greater,
      duration_lesser: $duration_lesser,
      chapters_greater: $chapters_greater,
      chapters_lesser: $chapters_lesser,
      volumes_greater: $volumes_greater,
      volumes_lesser: $volumes_lesser,
      averageScore_greater: $averageScore_greater,
      averageScore_lesser: $averageScore_lesser,
      weightedScore_greater: $weightedScore_greater,
      weightedScore_lesser: $weightedScore_lesser,
      popularity_greater: $popularity_greater,
      popularity_lesser: $popularity_lesser,
      isAdult: $isAdult,
      isLicensed: $isLicensed,
      onList: $onList
    ) {
      ...MediaCard
    }
  }
}";

/// The full AniList tag catalogue for the advanced filter's tag selectors.
/// Verified live: 430 tags, each with name, description, category, rank and
/// spoiler/adult flags; `id` is not needed by the selector.
pub(crate) const MEDIA_TAG_COLLECTION: &str = "query MediaTagCollection {
  MediaTagCollection {
    name
    description
    category
    rank
    isGeneralSpoiler
    isMediaSpoiler
    isAdult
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

/// `MediaAdvanced`'s variables: every optional filter is omitted when unset
/// (`None`/empty), so AniList never sees nulls or empty constraint lists.
/// `sort` always carries an effective ordering (`filters.effective_sort`), and
/// `type` is omitted only when the caller left the kind unset.
#[derive(Debug, Serialize)]
pub(crate) struct AdvancedVariables {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    pub sort: Vec<&'static str>,
    #[serde(rename = "format_in", skip_serializing_if = "Vec::is_empty")]
    pub format_in: Vec<&'static str>,
    #[serde(rename = "status_in", skip_serializing_if = "Vec::is_empty")]
    pub status_in: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season: Option<&'static str>,
    #[serde(rename = "seasonYear", skip_serializing_if = "Option::is_none")]
    pub season_year: Option<i32>,
    #[serde(rename = "startDate_greater", skip_serializing_if = "Option::is_none")]
    pub start_date_greater: Option<i32>,
    #[serde(rename = "startDate_lesser", skip_serializing_if = "Option::is_none")]
    pub start_date_lesser: Option<i32>,
    #[serde(rename = "endDate_greater", skip_serializing_if = "Option::is_none")]
    pub end_date_greater: Option<i32>,
    #[serde(rename = "endDate_lesser", skip_serializing_if = "Option::is_none")]
    pub end_date_lesser: Option<i32>,
    #[serde(rename = "genre_in", skip_serializing_if = "Vec::is_empty")]
    pub genre_in: Vec<String>,
    #[serde(rename = "genre_not_in", skip_serializing_if = "Vec::is_empty")]
    pub genre_not_in: Vec<String>,
    #[serde(rename = "tag_in", skip_serializing_if = "Vec::is_empty")]
    pub tag_in: Vec<String>,
    #[serde(rename = "tag_not_in", skip_serializing_if = "Vec::is_empty")]
    pub tag_not_in: Vec<String>,
    #[serde(rename = "minimumTagRank", skip_serializing_if = "Option::is_none")]
    pub minimum_tag_rank: Option<i32>,
    #[serde(rename = "tagCategory_in", skip_serializing_if = "Vec::is_empty")]
    pub tag_category_in: Vec<String>,
    #[serde(rename = "countryOfOrigin_in", skip_serializing_if = "Vec::is_empty")]
    pub country_of_origin_in: Vec<&'static str>,
    #[serde(rename = "source_in", skip_serializing_if = "Vec::is_empty")]
    pub source_in: Vec<&'static str>,
    #[serde(rename = "episodes_greater", skip_serializing_if = "Option::is_none")]
    pub episodes_greater: Option<i32>,
    #[serde(rename = "episodes_lesser", skip_serializing_if = "Option::is_none")]
    pub episodes_lesser: Option<i32>,
    #[serde(rename = "duration_greater", skip_serializing_if = "Option::is_none")]
    pub duration_greater: Option<i32>,
    #[serde(rename = "duration_lesser", skip_serializing_if = "Option::is_none")]
    pub duration_lesser: Option<i32>,
    #[serde(rename = "chapters_greater", skip_serializing_if = "Option::is_none")]
    pub chapters_greater: Option<i32>,
    #[serde(rename = "chapters_lesser", skip_serializing_if = "Option::is_none")]
    pub chapters_lesser: Option<i32>,
    #[serde(rename = "volumes_greater", skip_serializing_if = "Option::is_none")]
    pub volumes_greater: Option<i32>,
    #[serde(rename = "volumes_lesser", skip_serializing_if = "Option::is_none")]
    pub volumes_lesser: Option<i32>,
    #[serde(
        rename = "averageScore_greater",
        skip_serializing_if = "Option::is_none"
    )]
    pub average_score_greater: Option<i32>,
    #[serde(
        rename = "averageScore_lesser",
        skip_serializing_if = "Option::is_none"
    )]
    pub average_score_lesser: Option<i32>,
    #[serde(
        rename = "weightedScore_greater",
        skip_serializing_if = "Option::is_none"
    )]
    pub weighted_score_greater: Option<i32>,
    #[serde(
        rename = "weightedScore_lesser",
        skip_serializing_if = "Option::is_none"
    )]
    pub weighted_score_lesser: Option<i32>,
    #[serde(rename = "popularity_greater", skip_serializing_if = "Option::is_none")]
    pub popularity_greater: Option<i32>,
    #[serde(rename = "popularity_lesser", skip_serializing_if = "Option::is_none")]
    pub popularity_lesser: Option<i32>,
    #[serde(rename = "isAdult", skip_serializing_if = "Option::is_none")]
    pub is_adult: Option<bool>,
    #[serde(rename = "isLicensed", skip_serializing_if = "Option::is_none")]
    pub is_licensed: Option<bool>,
    #[serde(rename = "onList", skip_serializing_if = "Option::is_none")]
    pub on_list: Option<bool>,
    pub page: i32,
    #[serde(rename = "perPage")]
    pub per_page: i32,
}

fn bounded(value: Option<u32>, max: u32) -> Option<i32> {
    value.map(|value| value.min(max) as i32)
}

impl AdvancedVariables {
    pub(crate) fn new(query: MediaAdvancedQuery, page: crate::model::paging::Page) -> Self {
        let filters = query.filters;
        let text = query.text.trim().to_owned();
        let has_text = !text.is_empty();
        let sort = vec![filters.effective_sort(has_text).wire_name()];
        Self {
            search: has_text.then_some(text),
            kind: query.kind.map(MediaKind::wire_name),
            sort,
            format_in: filters
                .formats
                .iter()
                .map(|format| format.wire_name())
                .collect(),
            status_in: filters
                .statuses
                .iter()
                .map(|status| status.wire_name())
                .collect(),
            season: filters
                .season
                .filter(|season| *season != MediaSeason::Unknown)
                .map(MediaSeason::wire_name),
            season_year: filters.season_year,
            start_date_greater: filters.start_date_greater.map(|date| date.0),
            start_date_lesser: filters.start_date_lesser.map(|date| date.0),
            end_date_greater: filters.end_date_greater.map(|date| date.0),
            end_date_lesser: filters.end_date_lesser.map(|date| date.0),
            genre_in: filters.genres,
            genre_not_in: filters.excluded_genres,
            tag_in: filters.tags,
            tag_not_in: filters.excluded_tags,
            minimum_tag_rank: bounded(filters.minimum_tag_rank, 100),
            tag_category_in: filters.tag_categories,
            country_of_origin_in: filters
                .countries
                .iter()
                .map(|country| country.wire_name())
                .collect(),
            source_in: filters
                .sources
                .iter()
                .map(|source| source.wire_name())
                .collect(),
            episodes_greater: bounded(filters.episodes_min, i32::MAX as u32),
            episodes_lesser: bounded(filters.episodes_max, i32::MAX as u32),
            duration_greater: bounded(filters.duration_min, i32::MAX as u32),
            duration_lesser: bounded(filters.duration_max, i32::MAX as u32),
            chapters_greater: bounded(filters.chapters_min, i32::MAX as u32),
            chapters_lesser: bounded(filters.chapters_max, i32::MAX as u32),
            volumes_greater: bounded(filters.volumes_min, i32::MAX as u32),
            volumes_lesser: bounded(filters.volumes_max, i32::MAX as u32),
            average_score_greater: bounded(filters.average_score_min, 100),
            average_score_lesser: bounded(filters.average_score_max, 100),
            weighted_score_greater: bounded(filters.weighted_score_min, 100),
            weighted_score_lesser: bounded(filters.weighted_score_max, 100),
            popularity_greater: bounded(filters.popularity_min, i32::MAX as u32),
            popularity_lesser: bounded(filters.popularity_max, i32::MAX as u32),
            is_adult: filters.is_adult,
            is_licensed: filters.is_licensed,
            on_list: filters.on_list,
            page: page.page as i32,
            per_page: page.per_page as i32,
        }
    }
}
