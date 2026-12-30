//! Viewer/user queries.

use serde::Serialize;

pub(crate) const VIEWER: &str = "fragment MediaCard on Media {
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
fragment UserFields on User {
  id
  name
  about(asHtml: false)
  bannerImage
  siteUrl
  unreadNotificationCount
  avatar { large medium }
  options {
    titleLanguage
    displayAdultContent
    airingNotifications
    timezone
    profileColor
    staffNameLanguage
    restrictMessagesToFollowing
  }
  mediaListOptions {
    scoreFormat
    rowOrder
    animeList {
      customLists
      advancedScoring
      advancedScoringEnabled
      sectionOrder
      splitCompletedSectionByFormat
    }
    mangaList {
      customLists
      advancedScoring
      advancedScoringEnabled
      sectionOrder
      splitCompletedSectionByFormat
    }
  }
  statistics {
    anime { count meanScore standardDeviation minutesWatched episodesWatched chaptersRead volumesRead }
    manga { count meanScore standardDeviation minutesWatched episodesWatched chaptersRead volumesRead }
  }
  favourites {
    anime(perPage: 25) { nodes { ...MediaCard } }
    manga(perPage: 25) { nodes { ...MediaCard } }
  }
}
query Viewer { Viewer { ...UserFields } }";

pub(crate) const USER: &str = "fragment MediaCard on Media {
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
fragment CharacterSummary on Character {
  id
  name { full native alternative userPreferred }
  image { large medium }
  favourites
  siteUrl
}
fragment StaffSummary on Staff {
  id
  name { full native userPreferred }
  image { large medium }
  languageV2
  primaryOccupations
  favourites
  siteUrl
}
fragment UserFields on User {
  id
  name
  about(asHtml: false)
  bannerImage
  siteUrl
  isFollowing
  isFollower
  unreadNotificationCount
  donatorTier
  donatorBadge
  createdAt
  updatedAt
  avatar { large medium }
  options {
    titleLanguage
    displayAdultContent
    airingNotifications
    timezone
    profileColor
    staffNameLanguage
    restrictMessagesToFollowing
  }
  mediaListOptions {
    scoreFormat
    rowOrder
    animeList {
      customLists
      advancedScoring
      advancedScoringEnabled
      sectionOrder
      splitCompletedSectionByFormat
    }
    mangaList {
      customLists
      advancedScoring
      advancedScoringEnabled
      sectionOrder
      splitCompletedSectionByFormat
    }
  }
  statistics {
    anime {
      count
      meanScore
      standardDeviation
      minutesWatched
      episodesWatched
      chaptersRead
      volumesRead
      statuses(limit: 6) { status count }
      genres { genre count meanScore }
      tags { tag { id name } count meanScore }
      voiceActors { voiceActor { id name { full native userPreferred } } count meanScore }
      studios { studio { id name } count meanScore }
      staff { staff { id name { full native userPreferred } } count meanScore }
      formats { format count meanScore }
      scores { score count meanScore }
      releaseYears { releaseYear count meanScore }
      startYears { startYear count meanScore }
      lengths { length count meanScore }
    }
    manga {
      count
      meanScore
      standardDeviation
      minutesWatched
      episodesWatched
      chaptersRead
      volumesRead
      statuses(limit: 6) { status count }
      genres { genre count meanScore }
      tags { tag { id name } count meanScore }
      voiceActors { voiceActor { id name { full native userPreferred } } count meanScore }
      studios { studio { id name } count meanScore }
      staff { staff { id name { full native userPreferred } } count meanScore }
      formats { format count meanScore }
      scores { score count meanScore }
      releaseYears { releaseYear count meanScore }
      startYears { startYear count meanScore }
      lengths { length count meanScore }
    }
  }
  favourites {
    anime(perPage: 25) { nodes { ...MediaCard } }
    manga(perPage: 25) { nodes { ...MediaCard } }
    characters(perPage: 25) { nodes { ...CharacterSummary } }
    staff(perPage: 25) { nodes { ...StaffSummary } }
  }
}
query User($id: Int, $name: String) {
  User(id: $id, name: $name) { ...UserFields }
}";

/// ToggleFollow mutation; the API is toggle-based, so the return value is the
/// new `isFollowing` state.
pub(crate) const TOGGLE_FOLLOW: &str = "mutation ToggleFollow($userId: Int!) {
  ToggleFollow(userId: $userId) {
    id
    isFollowing
  }
}";

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UserVariables {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FollowVariables {
    pub user_id: i64,
}

/// The `UpdateUser` mutation. The schema takes the options as flat
/// arguments (verified on docs.anilist.co, July 2026: `UpdateUser(about,
/// titleLanguage, displayAdultContent, airingNotifications, scoreFormat,
/// rowOrder, profileColor, timezone, …)`), so the patch carries each changed
/// option as its own variable and only the changed ones travel — the entry
/// mutation's Patch philosophy. The echo reads back what the server stored.
pub(crate) const UPDATE_USER: &str = "mutation UpdateUser(
    $titleLanguage: UserTitleLanguage,
    $displayAdultContent: Boolean,
    $airingNotifications: Boolean,
    $scoreFormat: ScoreFormat,
    $timezone: String
  ) {
  UpdateUser(
    titleLanguage: $titleLanguage,
    displayAdultContent: $displayAdultContent,
    airingNotifications: $airingNotifications,
    scoreFormat: $scoreFormat,
    timezone: $timezone
  ) {
    id
    options {
      titleLanguage
      displayAdultContent
      airingNotifications
      timezone
    }
    mediaListOptions {
      scoreFormat
    }
  }
}";

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateUserVariables {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_adult_content: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub airing_notifications: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score_format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}
