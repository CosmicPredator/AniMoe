//! The startup bundle: one GraphQL request for the viewer plus the first
//! page of every signed-in surface the shell opens on (both collections,
//! both trending kinds, notifications and the following activity feed).
//!
//! The fields mirror the individual verified documents exactly; only the
//! root fields are aliased so one response can carry every block. Anything
//! missing from a partial response simply falls back to the individual
//! store load.

use serde::Serialize;

pub(crate) const STARTUP: &str = "fragment StartupPageInfo on PageInfo {
  hasNextPage
}
fragment StartupMediaCard on Media {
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
fragment StartupUserFields on User {
  id
  name
  siteUrl
  unreadNotificationCount
  avatar { large medium }
  options {
    titleLanguage
    displayAdultContent
    airingNotifications
    timezone
  }
  mediaListOptions {
    scoreFormat
    animeList { customLists }
    mangaList { customLists }
  }
}
fragment StartupCollection on MediaListCollection {
  hasNextChunk
  lists {
    name
    isCustomList
    isSplitCompletedList
    status
    entries {
      id
      userId
      mediaId
      status
      score(format: POINT_100)
      progress
      progressVolumes
      repeat
      private
      notes
      hiddenFromStatusLists
      customLists(asArray: true)
      startedAt { year month day }
      completedAt { year month day }
      updatedAt
      createdAt
      media {
        id
        type
        episodes
        chapters
        volumes
        title { romaji english native userPreferred }
        synonyms
        coverImage { extraLarge large medium color }
        siteUrl
        format
        genres
        tags { name category isAdult }
        status
        countryOfOrigin
        season
        seasonYear
        startDate { year month day }
        averageScore
        popularity
        nextAiringEpisode { airingAt timeUntilAiring episode }
      }
    }
  }
}
query Startup($userId: Int!) {
  Viewer { ...StartupUserFields }
  animeCollection: MediaListCollection(userId: $userId, type: ANIME, chunk: 1, perChunk: 500) {
    ...StartupCollection
  }
  mangaCollection: MediaListCollection(userId: $userId, type: MANGA, chunk: 1, perChunk: 500) {
    ...StartupCollection
  }
  trendingAnime: Page(page: 1, perPage: 5) {
    pageInfo { ...StartupPageInfo }
    media(type: ANIME, sort: [TRENDING_DESC]) { ...StartupMediaCard }
  }
  trendingManga: Page(page: 1, perPage: 5) {
    pageInfo { ...StartupPageInfo }
    media(type: MANGA, sort: [TRENDING_DESC]) { ...StartupMediaCard }
  }
  notificationsPage: Page(page: 1, perPage: 20) {
    pageInfo { ...StartupPageInfo }
    notifications {
      __typename
      ... on AiringNotification { id type createdAt contexts episode media { title { userPreferred } coverImage { medium } } }
      ... on ActivityLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityMentionNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityMessageNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityReplyNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityReplySubscribedNotification { id type createdAt context user { id name avatar { large } } }
      ... on ActivityReplyLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on FollowingNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentMentionNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentReplyNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentSubscribedNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadCommentLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on ThreadLikeNotification { id type createdAt context user { id name avatar { large } } }
      ... on RelatedMediaAdditionNotification { id type createdAt context media { title { userPreferred } coverImage { medium } } }
      ... on MediaDataChangeNotification { id type createdAt context media { title { userPreferred } coverImage { medium } } }
      ... on MediaMergeNotification { id type createdAt context media { title { userPreferred } coverImage { medium } } }
      ... on MediaDeletionNotification { id type createdAt deletedMediaTitle }
      ... on MediaSubmissionUpdateNotification { id type createdAt contexts }
      ... on StaffSubmissionUpdateNotification { id type createdAt contexts }
      ... on CharacterSubmissionUpdateNotification { id type createdAt contexts }
    }
  }
  activityPage: Page(page: 1, perPage: 20) {
    pageInfo { ...StartupPageInfo }
    activities(isFollowing: true, sort: [ID_DESC]) {
      __typename
      ... on TextActivity {
        id
        userId
        type
        text(asHtml: false)
        createdAt
        replyCount
        likeCount
        isLiked
        isPinned
        isLocked
        isSubscribed
        siteUrl
        user { id name avatar { large medium } }
      }
      ... on ListActivity {
        id
        userId
        type
        status
        progress
        createdAt
        replyCount
        likeCount
        isLiked
        isPinned
        isLocked
        isSubscribed
        siteUrl
        user { id name avatar { large medium } }
        media {
          id
          type
          format
          episodes
          chapters
          averageScore
          seasonYear
          title { romaji english native userPreferred }
          coverImage { extraLarge large medium color }
        }
      }
      ... on MessageActivity {
        id
        recipientId
        messengerId
        type
        message(asHtml: false)
        isPrivate
        createdAt
        replyCount
        likeCount
        isLiked
        isPinned
        isLocked
        isSubscribed
        siteUrl
        messenger { id name avatar { large medium } }
        recipient { id name avatar { large medium } }
      }
    }
  }
}";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartupVariables {
    pub user_id: i64,
}
