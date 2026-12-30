//! Character, staff and user search + detail queries.
//!
//! Verified live against graphql.anilist.co:
//! - `Page.characters` / `Page.staff` / `Page.users` accept `search` and
//!   `sort: [SEARCH_MATCH]` (one child field per `Page`, so each search has
//!   its own document).
//! - `Character.media` edges are `MediaEdge`s (`characterRole`,
//!   `voiceActors(language:)`), while `Staff.characters` edges are
//!   `CharacterEdge`s whose role field is `role`, not `characterRole`; its
//!   sort enum is `CharacterSort`, which has no `POPULARITY_DESC` (we use
//!   `FAVOURITES_DESC`).

use serde::Serialize;

pub(crate) const CHARACTER_SEARCH: &str = "fragment CharacterSummary on Character {
  id
  name { full native alternative userPreferred }
  image { large medium }
  favourites
  siteUrl
}
query CharacterSearch($search: String!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    characters(search: $search, sort: [SEARCH_MATCH]) {
      ...CharacterSummary
    }
  }
}";

pub(crate) const STAFF_SEARCH: &str = "fragment StaffSummary on Staff {
  id
  name { full native userPreferred }
  image { large medium }
  languageV2
  primaryOccupations
  favourites
  siteUrl
}
query StaffSearch($search: String!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    staff(search: $search, sort: [SEARCH_MATCH]) {
      ...StaffSummary
    }
  }
}";

pub(crate) const USER_SEARCH: &str =
    "query UserSearch($search: String!, $page: Int!, $perPage: Int!) {
  Page(page: $page, perPage: $perPage) {
    pageInfo { total perPage currentPage lastPage hasNextPage }
    users(search: $search, sort: [SEARCH_MATCH]) {
      id
      name
      avatar { large medium }
      bannerImage
      siteUrl
      isFollowing
    }
  }
}";

/// Character detail: profile fields plus up to 25 popular media appearances,
/// each with its role and Japanese/English casts. Description is markdown
/// (`asHtml: false`).
pub(crate) const CHARACTER_DETAIL: &str = "fragment MediaCard on Media {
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
query Character($id: Int!) {
  Character(id: $id) {
    id
    name { full native alternative userPreferred }
    image { large medium }
    description(asHtml: false)
    gender
    dateOfBirth { year month day }
    age
    bloodType
    favourites
    siteUrl
    isFavourite
    media(page: 1, perPage: 25, sort: [POPULARITY_DESC]) {
      edges {
        characterRole
        voiceActors(language: JAPANESE) {
          id
          name { full native userPreferred }
          image { large medium }
          languageV2
          primaryOccupations
          favourites
          siteUrl
        }
        englishVoiceActors: voiceActors(language: ENGLISH) {
          id
          name { full native userPreferred }
          image { large medium }
          languageV2
          primaryOccupations
          favourites
          siteUrl
        }
        node { ...MediaCard }
      }
    }
  }
}";

/// Staff detail: profile fields plus production credits and voiced
/// characters (`characters` edges expose `role`; see module docs).
pub(crate) const STAFF_DETAIL: &str = "fragment MediaCard on Media {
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
query Staff($id: Int!) {
  Staff(id: $id) {
    id
    name { full native userPreferred }
    languageV2
    image { large medium }
    description(asHtml: false)
    primaryOccupations
    gender
    dateOfBirth { year month day }
    dateOfDeath { year month day }
    age
    yearsActive
    homeTown
    bloodType
    favourites
    siteUrl
    isFavourite
    staffMedia(page: 1, perPage: 25, sort: [POPULARITY_DESC]) {
      edges {
        staffRole
        node { ...MediaCard }
      }
    }
    characters(page: 1, perPage: 25, sort: [FAVOURITES_DESC]) {
      edges {
        role
        node { ...CharacterSummary }
      }
    }
  }
}";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PeopleSearchVariables {
    pub search: String,
    pub page: i32,
    pub per_page: i32,
}
