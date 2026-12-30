# AniMoe — Data Model

Status: **Design — awaiting approval.** Domain-model design for the `anilist` crate.
Parent document: `docs/architecture.md`. API/transport details: `docs/api-design.md`;
persistence of these models: `docs/database-schema.md`.

---

## 1. Principles

- **Presentation-independent:** model structs mention neither `gpui` (not even `SharedString` —
  use `String`/`Arc<str>`) nor GraphQL documents. The router carries ids as `SharedString`
  rendered *at the boundary* (reference precedent: "IDs are `SharedString` parsed at the
  boundary", `router/src/lib.rs:386-414`).
- **Wire-independence:** no codegen (`cynic`/`graphql-client`) types leak across the boundary.
  Raw wire structs live in a private `graph/` submodule; hand-written `from_wire` conversions
  populate the models. AniList's schema is small and stable enough that hand-written wire
  structs (~20) with recorded-JSON fixture tests are cheaper than codegen and keep the domain
  models truly independent. Revisit only if schema churn becomes real.
- **Forward compatibility:** no `deny_unknown_fields`; enums get catch-all variants; payloads
  persisted as canonical JSON columns (see `docs/database-schema.md`) so new API fields never
  break old caches.
- **One `Media` for anime and manga:** AniList itself uses a single `Media` type discriminated
  by `type: ANIME|MANGA`; two Rust structs would duplicate every operation, view and cache
  table. Progress semantics (episodes vs chapters) are expressed by kind-parameterized helpers,
  not duplicated structs.

## 2. Crate layout

```
anilist/src/
├── model/            # presentation-independent domain structs (public)
│   ├── media.rs      Media, MediaTitle, CoverImage, MediaTrailer, MediaTag, Genre, MediaSeason
│   ├── list.rs       MediaListEntry, MediaListStatus, MediaList, MediaListCollection
│   ├── user.rs       User, Viewer, UserOptions, UserStatistics
│   ├── activity.rs   Activity (+Text/Message/List variants), ActivityReply
│   ├── notify.rs     Notification (+NotificationKind)
│   ├── airing.rs     AiringSchedule, AiringEntry, NextAiring
│   ├── ids.rs        typed id newtypes
│   └── paging.rs     Paged<T>, Page
├── graph/            # private: raw wire types + scalars + response envelope
│   ├── scalar.rs     FuzzyDateInt, Json, Duration wire forms
│   └── response.rs   { data, errors } envelope
├── ops/              # operation traits (docs/api-design.md)
├── queries/          # GraphQL documents as constants (docs/api-design.md)
├── convert.rs        # hand-written wire → model conversions, unit-tested per shape
├── auth.rs           # OAuth flow (docs/api-design.md §5)
└── throttle.rs       # rate limiter (docs/api-design.md §4)
```

## 3. Typed identifiers

```rust
#[serde(transparent)] pub struct MediaId(pub u32);
#[serde(transparent)] pub struct UserId(pub u32);
#[serde(transparent)] pub struct ActivityId(pub u32);
#[serde(transparent)] pub struct ListEntryId(pub u32);
```

Purpose: stop cross-entity id confusion at compile time; `Display` renders the bare number for
router destinations (`Destination::Media(kind, SharedString)`).

## 4. Core types

### 4.1 Media

```rust
pub enum MediaKind  { Anime, Manga }                       // UI/router discriminator
pub enum MediaFormat { Tv, TvShort, Movie, Special, Ova, Ona, Music, Manga, Novel, OneShot,
                       #[serde(other)] Unknown }

pub struct Media {
    pub id: MediaId,
    pub kind: MediaKind,
    pub format: MediaFormat,
    pub title: MediaTitle,             // romaji / english / native — each Option<String>
    pub cover_image: CoverImage,       // extra_large / large / medium / color
    pub banner_image: Option<String>,
    pub description: Option<String>,   // HTML from AniList; sanitized at render time
    pub genres: Vec<String>,
    pub tags: Vec<MediaTag>,
    pub studios: Vec<Studio>,          // anime only (empty for manga)
    pub season: Option<MediaSeason>,   // anime only
    pub season_year: Option<i32>,
    pub start_date: Option<FuzzyDate>,
    pub end_date: Option<FuzzyDate>,
    pub episodes: Option<u32>,         // anime only
    pub chapters: Option<u32>,         // manga only
    pub volumes: Option<u32>,          // manga only
    pub duration: Option<u32>,         // minutes per episode (anime)
    pub status: MediaStatus,           // Finished|Releasing|NotYetReleased|Cancelled|Hiatus (+Unknown)
    pub source: Option<MediaSource>,
    pub average_score: Option<u8>,     // 0–100
    pub mean_score: Option<u8>,
    pub popularity: Option<u32>,
    pub favourites: Option<u32>,
    pub country_of_origin: Option<CountryCode>,
    pub is_adult: bool,
    pub site_url: String,
    pub next_airing: Option<NextAiring>,   // anime only
    pub relations: Vec<MediaEdge>,     // filled only by detail queries (fields_hash, DB §2)
    pub characters: Vec<CharacterEdge>,// filled only by detail queries
    pub staff: Vec<StaffEdge>,         // filled only by detail queries
    pub average_popularity_scored: Option<u8>, // as needed by discover sorts
}

impl Media {
    pub fn is_anime(&self) -> bool;
    pub fn is_manga(&self) -> bool;
    pub fn progress_units(&self) -> Option<&str>; // "episodes" | "chapters"
}
```

Design notes:
- Detail-only fields (`relations`, `characters`, `staff`) default empty for list-page media —
  partial rows are marked by `fields_hash` in the cache (DB §2), never treated as complete.
- `description` is AniList HTML; sanitization/stripping happens in `views` rendering, not in the
  model (models never carry rendering policy).

### 4.2 List entries (the user's library)

```rust
pub enum MediaListStatus { Current, Planning, Completed, Dropped, Paused, Repeating,
                           #[serde(other)] Unknown }

pub struct MediaListEntry {
    pub id: ListEntryId,               // server-assigned; None until first save
    pub user_id: UserId,
    pub media_id: MediaId,
    pub kind: MediaKind,               // derived from the media's type at parse time
    pub status: MediaListStatus,
    pub progress: u32,                 // episodes (anime) or chapters (manga)
    pub progress_volumes: Option<u32>, // manga
    pub score: Option<Score>,          // raw 0–100, format applied at render
    pub repeat_count: u32,
    pub notes: Option<String>,
    pub started_at: Option<FuzzyDate>,
    pub finished_at: Option<FuzzyDate>,
    pub private: bool,
    pub custom_lists: Vec<CustomListRef>,
    pub server_updated_at: Option<u64>,// epoch — reconciliation key (DB §4)
    pub local_updated_at: u64,         // dirty-tracking (DB §4)
}

pub struct MediaListCollection { pub lists: Vec<MediaList> }  // status/custom-list buckets
```

`Score` is a newtype over the 0–100 raw value AniList always sends, with render-time
presentation per the user's score format (`POINT_100/POINT_10/POINT_5/POINT_3/POINT_10_DECIMAL`)
resolved from `Viewer` options — the *model* stores raw; presentation lives in `views`.

### 4.3 User

```rust
pub struct Viewer {        // authenticated self — includes options
    pub user: User,
    pub options: ViewerOptions,   // title language, display of adult content, score format,
                                  // airing notification prefs — drives UI behavior
}
pub struct User {
    pub id: UserId,
    pub name: String,
    pub avatar: Avatar,           // large/medium image urls
    pub banner_image: Option<String>,
    pub about: Option<String>,
    pub statistics: Option<UserStatistics>,  // anime/manga blocks: count, mean score,
                                              // episodes watched, time spent, chapters read
    pub favourites: Vec<Media>,   // filled by profile queries
    pub site_url: String,
}
```

### 4.4 Activity, notifications, airing

```rust
pub enum Activity {                    // internally-tagged on __typename, catch-all variant
    Text { id: ActivityId, body: String, /* likes, replies count */ },
    Message { id: ActivityId, body: String },
    List { id: ActivityId, entry: Box<MediaListEntry>, media: Box<Media> },
    #[serde(other)] Unknown,
}

pub enum NotificationKind {            // AniList types, each mapped
    AiringMedia, ActivityMedia, ActivityMessage, ActivityMention, ActivityReply,
    ActivityLike, ActivityReplyLike, Follow, MediaDataChange, MediaMerge, MediaDeletion,
    #[serde(other)] Unknown,
}
pub struct Notification { pub id: u64, pub kind: NotificationKind, pub created_at: u64,
                          pub read: bool, pub payload: NotificationPayload }

pub struct NextAiring { pub episode: u32, pub airing_at: u64, pub countdown_seconds: u64 }
pub struct AiringEntry { pub media: Media, pub airing: NextAiring }
```

## 5. Scalars

| AniList scalar | Rust type | Notes |
|---|---|---|
| `Int` | `i32` / `u32` | |
| `String` | `String` | |
| `Boolean` | `bool` | |
| `Float` | `f64` | |
| `Json` | `serde_json::Value` | contained to `graph/scalar.rs` |
| `FuzzyDateInt` | `FuzzyDate` newtype over `i32` | `YYYYMMDD`; `0` = unset (Option-like via `is_zero()`); conversions to `jiff::civil::date`. **jiff, not chrono** — follows the reference stack decision (`sonora-analysis.md` §1) |
| Enums | Rust enums + `#[serde(other)] Unknown` | AniList adds values over time; an unexpected wire value degrades instead of failing the response |

## 6. Serde strategy

- `#[derive(Serialize, Deserialize)]`, `#[serde(rename_all = "camelCase")]` on wire structs;
  models use plain field names (conversions rename explicitly).
- Polymorphic types (`Activity`, `Notification`) parse with `#[serde(tag = "__typename")]`
  internally-tagged enums + catch-all variants.
- No `deny_unknown_fields`; unknown fields dropped (forward compatibility).
- `Option<T>` everywhere the wire allows null; semantic nulls ("user hasn't scored" vs "field
  not requested") handled by parse-time view structs, not model complexity.

## 7. Conversion layer

Every wire shape gets an explicit `from_wire(graph::X) -> model::X` in `anilist/src/convert.rs`,
hand-written and unit-tested against **recorded JSON fixtures** (one fixture per shape, incl.
one per known enum value and one exercising the `Unknown` catch-all). Fixtures live in
`anilist/src/convert/tests/fixtures/`. This is the single place wire shapes are known.

## 8. Invariants the rest of the system may rely on

1. A `Media` with `kind == Manga` never reports episode fields, and vice versa (enforced at
   parse; fixtures assert).
2. `MediaListEntry.kind` always equals its media's kind.
3. Scores are always raw 0–100.
4. `Paged<T> { items, page, per_page, has_next }` mirrors AniList's `pageInfo` (no cursors exist
   in the API; page numbers only, with a `Page::next()` helper).
5. Detail-only collections are empty on list-page models — never guess completeness; the cache
   uses `fields_hash` (`docs/database-schema.md` §2).

## 9. Risks & open questions

- **Schema drift:** new enum values / notification kinds → catch-alls degrade gracefully;
  fixture tests updated per observed drift. (Architecture R10.)
- **Adult content:** `is_adult` must gate rendering + fetching of cover/banner for safe mode —
  enforced via `ViewerOptions` at the state layer, not in the model.
- Open (from architecture.md §15): none specific to the data model beyond schema-drift policy;
  the title-language preference (`ViewerOptions.title_language`) is confirmed as the source of
  truth for which title `views` displays.
