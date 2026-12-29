//! List queries and mutations: collection, save, delete.
//!
//! Save semantics (verified contract):
//! - write `scoreRaw: Int` (0–100), never `score`;
//! - `finished_at` maps to the `completedAt` argument — `finishedAt` is not
//!   a mutation argument;
//! - `customLists` is `[String]` and is only sent when the user edited it;
//! - `Unchanged` patch fields are omitted, `Clear` sends JSON `null`.

use serde_json::{Map, Value};

use crate::model::date::FuzzyDate;
use crate::model::list::{EntryMutation, EntryTarget, Patch, Score};

/// Entries requested per collection chunk: the API's maximum. A list longer
/// than this answers `hasNextChunk: true` and continues in the next chunk.
pub(crate) const COLLECTION_PER_CHUNK: i64 = 500;

pub(crate) const COLLECTION: &str =
    "query Collection($userId: Int, $userName: String, $type: MediaType!, $chunk: Int, $perChunk: Int) {
  MediaListCollection(userId: $userId, userName: $userName, type: $type, chunk: $chunk, perChunk: $perChunk) {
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
}";

pub(crate) const SAVE_ENTRY: &str = "mutation SaveEntry(
  $id: Int
  $mediaId: Int
  $status: MediaListStatus
  $scoreRaw: Int
  $progress: Int
  $progressVolumes: Int
  $repeat: Int
  $private: Boolean
  $notes: String
  $customLists: [String]
  $hiddenFromStatusLists: Boolean
  $startedAt: FuzzyDateInput
  $completedAt: FuzzyDateInput
) {
  SaveMediaListEntry(
    id: $id
    mediaId: $mediaId
    status: $status
    scoreRaw: $scoreRaw
    progress: $progress
    progressVolumes: $progressVolumes
    repeat: $repeat
    private: $private
    notes: $notes
    customLists: $customLists
    hiddenFromStatusLists: $hiddenFromStatusLists
    startedAt: $startedAt
    completedAt: $completedAt
  ) {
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
    media { id type }
  }
}";

pub(crate) const DELETE_ENTRY: &str = "mutation DeleteEntry($id: Int!) {
  DeleteMediaListEntry(id: $id) { deleted }
}";

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CollectionVariables {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub chunk: i64,
    pub per_chunk: i64,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeleteVariables {
    pub id: i64,
}

/// Builds the `SaveEntry` variables from an [`EntryMutation`].
///
/// Patch mapping: `Unchanged` omits the variable, `Clear` sends JSON `null`,
/// `Set` sends the value. Score uses the `scoreRaw` argument. Dates are
/// `FuzzyDateInput` objects with `null` for unknown parts.
pub(crate) fn save_variables(entry: &EntryMutation) -> Value {
    let mut vars = Map::new();
    match &entry.target {
        EntryTarget::New { media_id } => {
            vars.insert(
                "mediaId".to_string(),
                Value::from(i64::from(media_id.get())),
            );
        }
        EntryTarget::Update { id } => {
            vars.insert("id".to_string(), Value::from(i64::from(id.get())));
        }
    }
    if let Some(status) = entry.status {
        vars.insert("status".to_string(), Value::from(status.wire_name()));
    }
    if let Some(progress) = entry.progress {
        vars.insert("progress".to_string(), Value::from(i64::from(progress)));
    }
    patch_scalar(
        &mut vars,
        "progressVolumes",
        &entry.progress_volumes,
        |volumes| Value::from(i64::from(volumes)),
    );
    if let Some(repeat) = entry.repeat {
        vars.insert("repeat".to_string(), Value::from(i64::from(repeat)));
    }
    patch_scalar(&mut vars, "scoreRaw", &entry.score, score_raw);
    patch_scalar(&mut vars, "private", &entry.private, Value::from);
    patch_scalar(&mut vars, "notes", &entry.notes, Value::from);
    patch_scalar(&mut vars, "customLists", &entry.custom_lists, |lists| {
        serde_json::to_value(lists).unwrap_or(Value::Null)
    });
    patch_scalar(
        &mut vars,
        "hiddenFromStatusLists",
        &entry.hidden_from_status_lists,
        Value::from,
    );
    patch_scalar(&mut vars, "startedAt", &entry.started_at, fuzzy_date_value);
    patch_scalar(
        &mut vars,
        "completedAt",
        &entry.completed_at,
        fuzzy_date_value,
    );
    Value::Object(vars)
}

/// Inserts `Set(value)`, `Value::Null` for `Clear`, nothing for `Unchanged`.
fn patch_scalar<T: Clone>(
    vars: &mut Map<String, Value>,
    name: &str,
    patch: &Patch<T>,
    convert: impl Fn(T) -> Value,
) {
    match patch {
        Patch::Unchanged => {}
        Patch::Clear => {
            vars.insert(name.to_string(), Value::Null);
        }
        Patch::Set(value) => {
            vars.insert(name.to_string(), convert(value.clone()));
        }
    }
}

/// Builds a `FuzzyDateInput` variable; unknown parts are `null`.
fn fuzzy_date_value(date: FuzzyDate) -> Value {
    crate::graph::scalar::fuzzy_date_input(&date)
}

/// Raw 0–100 score encoded as the `scoreRaw` integer argument.
pub(crate) fn score_raw(score: Score) -> Value {
    Value::from((score.0.round() as i64).clamp(0, 100))
}
