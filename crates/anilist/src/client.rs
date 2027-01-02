//! Client, configuration and the request pipeline.
//!
//! Pipeline: build body → throttle → send → classify (429/401/403/404/5xx/
//! 200) → envelope parse → wire→model conversion. Retry policies (queries
//! only): single retry for dropped connections; 5xx backoff; 429 retries up
//! to the limiter's `max_retries` while `Retry-After <= max_retry_wait`.
//! Mutations never auto-retry.
//!
//! Logging discipline: operations are logged with name/kind/page only. No
//! response bodies, no authorization values.

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{ApiError, GraphqlError};
use crate::graph::response::Envelope;
use crate::ops::{
    ActivityOps, ListOps, MediaOps, NotifyOps, PeopleOps, ReviewOps, SearchQuery, SeasonQuery,
    UserOps, UserRef,
};
use crate::throttle::RateLimiter;
use crate::token::SecretToken;
use crate::transport::{HttpRequest, HttpResponse, Transport, TransportError};

/// The AniList GraphQL endpoint; always POST, JSON envelope.
pub const ENDPOINT: &str = "https://graphql.anilist.co";

/// Whether an operation may be retried on failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationKind {
    Query,
    Mutation,
}

/// Names an operation for tracing and retry policy.
#[derive(Clone, Copy, Debug)]
pub struct Operation {
    pub name: &'static str,
    pub kind: OperationKind,
}

impl Operation {
    pub(crate) const fn query(name: &'static str) -> Self {
        Self {
            name,
            kind: OperationKind::Query,
        }
    }

    pub(crate) const fn mutation(name: &'static str) -> Self {
        Self {
            name,
            kind: OperationKind::Mutation,
        }
    }
}

/// Holds the current access token. Shared by the client and the session
/// layer; reads are lock-scoped clones.
#[derive(Clone, Default)]
pub struct TokenSource(Arc<RwLock<Option<SecretToken>>>);

impl TokenSource {
    pub fn new(token: Option<SecretToken>) -> Self {
        Self(Arc::new(RwLock::new(token)))
    }

    /// Replaces the token (`None` signs out).
    pub fn set(&self, token: Option<SecretToken>) {
        if let Ok(mut slot) = self.0.write() {
            *slot = token;
        }
    }

    /// Clones the current token, if any.
    pub fn snapshot(&self) -> Option<SecretToken> {
        self.0.read().ok().and_then(|slot| slot.clone())
    }

    pub fn is_some(&self) -> bool {
        self.0.read().map(|slot| slot.is_some()).unwrap_or(false)
    }
}

impl std::fmt::Debug for TokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSource")
            .field("set", &self.is_some())
            .finish()
    }
}

/// Client dependencies. `transport` is abstract so tests inject mocks and
/// `state` never touches reqwest.
#[derive(Clone)]
pub struct Config {
    pub token: TokenSource,
    pub transport: Arc<dyn Transport>,
    pub throttle: Arc<RateLimiter>,
}

impl Config {
    pub fn new(
        transport: Arc<dyn Transport>,
        token: TokenSource,
        throttle: Arc<RateLimiter>,
    ) -> Self {
        Self {
            token,
            transport,
            throttle,
        }
    }
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("token", &self.token)
            .field("throttle", &self.throttle.config())
            .finish_non_exhaustive()
    }
}

/// The AniList client: concrete implementor of all five ops traits.
pub struct AniList {
    config: Config,
}

impl std::fmt::Debug for AniList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AniList")
            .field("config", &self.config)
            .finish()
    }
}

impl AniList {
    pub fn new(config: Config) -> Self {
        Self { config }
    }

    pub fn token(&self) -> TokenSource {
        self.config.token.clone()
    }

    pub fn throttle(&self) -> Arc<RateLimiter> {
        self.config.throttle.clone()
    }

    /// A plain HTTP GET to a **non-AniList** URL: the state layer's local
    /// integrations (a media player's HTTP interface on localhost) reach it
    /// through the same shared client. No bearer token is added, the request
    /// skips the throttle and the GraphQL envelope entirely, and non-2xx
    /// answers fail with [`ApiError::Http`]. The caller builds the headers
    /// (e.g. a player's basic-auth line) and parses the body.
    pub async fn get_text(&self, request: HttpRequest) -> Result<String, ApiError> {
        let response = self
            .config
            .transport
            .get(request)
            .await
            .map_err(transport_error)?;
        if !(200..300).contains(&response.status) {
            return Err(ApiError::Http {
                status: response.status,
                body: None,
            });
        }
        response.body_text().map(str::to_owned)
    }

    /// Serializes the request body. Variables skip `None` fields and
    /// `Patch::Unchanged` by construction; `variables: None` omits the key.
    fn build_request(
        &self,
        operation: Operation,
        query: &'static str,
        variables: Option<Value>,
    ) -> HttpRequest {
        let mut body = serde_json::Map::new();
        body.insert("query".to_string(), Value::from(query));
        if let Some(variables) = variables {
            body.insert("variables".to_string(), variables);
        }
        let body_bytes = serde_json::to_vec(&Value::Object(body))
            .expect("static GraphQL body serialization cannot fail");
        let mut headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "application/json".to_string()),
            (
                "User-Agent".to_string(),
                concat!("AniMoe/", env!("CARGO_PKG_VERSION")).to_string(),
            ),
        ];
        if let Some(token) = self.config.token.snapshot() {
            headers.push((
                "Authorization".to_string(),
                format!("Bearer {}", token.expose()),
            ));
        }
        let _ = operation;
        HttpRequest {
            url: ENDPOINT.to_string(),
            headers,
            body: body_bytes,
        }
    }

    /// Executes one operation through the full pipeline.
    pub(crate) async fn execute<T: DeserializeOwned>(
        &self,
        operation: Operation,
        query: &'static str,
        variables: Option<Value>,
    ) -> Result<T, ApiError> {
        let is_query = operation.kind == OperationKind::Query;
        let config = self.config.throttle.config();
        let mut rate_retries: u8 = 0;
        let mut server_retries: u8 = 0;
        let mut connect_retried = false;

        loop {
            self.config.throttle.acquire().await;
            let request = self.build_request(operation, query, variables.clone());
            let started = Instant::now();
            let response = self.config.transport.send(request).await;
            tracing::debug!(
                op = operation.name,
                kind = ?operation.kind,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "anilist request finished"
            );

            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    // Queries retry a dropped connection exactly once;
                    // mutations and other transport errors fail fast.
                    if is_query && !connect_retried && error.is_connect() {
                        connect_retried = true;
                        tracing::warn!(op = operation.name, "connection dropped; retrying once");
                        continue;
                    }
                    return Err(transport_error(error));
                }
            };

            self.note_rate_limit_headers(&response);

            match response.status {
                429 => {
                    let retry_after = self.retry_after_from(&response);
                    self.config.throttle.penalize(retry_after);
                    // Mutations never auto-retry rate limits.
                    if is_query
                        && retry_after <= config.max_retry_wait
                        && rate_retries < config.max_retries
                    {
                        rate_retries += 1;
                        tracing::warn!(
                            op = operation.name,
                            retry = rate_retries,
                            "rate limited; retrying query"
                        );
                        continue;
                    }
                    return Err(ApiError::RateLimited { retry_after });
                }
                401 => return Err(ApiError::Auth),
                404 => return Err(ApiError::NotFound),
                403 => {
                    // API disabled or IP blocked; deliberately not `Auth`.
                    return Err(ApiError::Http {
                        status: 403,
                        body: None,
                    });
                }
                status if (500..600).contains(&status) => {
                    // 5xx: queries back off 0.5 s → 1 s (+ jitter), max 2
                    // retries (docs/api-design.md: "2 attempts"); mutations
                    // fail immediately.
                    if is_query && server_retries < 2 {
                        server_retries += 1;
                        let backoff = backoff_delay(server_retries);
                        tracing::warn!(
                            op = operation.name,
                            retry = server_retries,
                            status,
                            "server error; retrying query"
                        );
                        tokio::time::sleep(backoff).await;
                        continue;
                    }
                    return Err(ApiError::Http { status, body: None });
                }
                _ => return self.parse_envelope(operation, &response),
            }
        }
    }

    /// Feeds `X-RateLimit-*` headers into the limiter so the bucket drains
    /// when the server reports zero remaining requests.
    fn note_rate_limit_headers(&self, response: &HttpResponse) {
        let limit = response
            .header("X-RateLimit-Limit")
            .and_then(|value| value.trim().parse::<u32>().ok());
        let remaining = response
            .header("X-RateLimit-Remaining")
            .and_then(|value| value.trim().parse::<u32>().ok());
        let reset_at = Self::reset_wait(response).map(|wait| SystemTime::now() + wait);
        self.config
            .throttle
            .note_headers(limit, remaining, reset_at);
    }

    /// Upper bound for waits derived from `X-RateLimit-Reset` so a
    /// malformed or absurd header can never brick the limiter.
    const MAX_RESET_WAIT: Duration = Duration::from_secs(3600);

    /// Resolves the wait implied by `X-RateLimit-Reset`.
    ///
    /// Per <https://docs.anilist.co/guide/rate-limiting> the header is a
    /// **Unix timestamp** in seconds (sent alongside
    /// `X-RateLimit-Remaining: 0` on every 429), not a delta. The single
    /// interpretation shared by [`Self::note_rate_limit_headers`] and
    /// [`Self::retry_after_from`] lives here: the wait is `reset − now`,
    /// clamped to `[0, MAX_RESET_WAIT]`. Returns `None` when the header is
    /// absent or non-numeric.
    fn reset_wait(response: &HttpResponse) -> Option<Duration> {
        let reset = response
            .header("X-RateLimit-Reset")
            .and_then(|value| value.trim().parse::<i64>().ok())?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64);
        let max_wait = Self::MAX_RESET_WAIT.as_secs() as i64;
        let wait = reset.saturating_sub(now).clamp(0, max_wait);
        Some(Duration::from_secs(wait as u64))
    }

    /// Resolves the wait time for a 429: `Retry-After` when present, else
    /// the bounded `X-RateLimit-Reset` wait (a Unix timestamp), else the
    /// limiter default (60 s).
    fn retry_after_from(&self, response: &HttpResponse) -> Duration {
        let config = self.config.throttle.config();
        if let Some(seconds) = response
            .header("Retry-After")
            .and_then(|value| value.trim().parse::<f64>().ok())
        {
            return Duration::from_secs_f64(seconds.clamp(0.0, 3600.0));
        }
        Self::reset_wait(response).unwrap_or(config.default_retry_after)
    }

    /// Parses the GraphQL envelope from a 2xx/4xx response.
    ///
    /// Partial data + errors → return data with a warning; data: null +
    /// errors → `Graphql`; no envelope → `Parse`.
    fn parse_envelope<T: DeserializeOwned>(
        &self,
        operation: Operation,
        response: &HttpResponse,
    ) -> Result<T, ApiError> {
        let text = response.body_text()?;
        if text.trim().is_empty() {
            return Err(ApiError::Parse(format!(
                "empty response body from {}",
                operation.name
            )));
        }
        let envelope: Envelope<Value> = serde_json::from_str(text)
            .map_err(|error| ApiError::Parse(format!("invalid GraphQL envelope: {error}")))?;
        let errors: Vec<GraphqlError> = envelope
            .errors
            .as_deref()
            .map(crate::graph::response::convert_errors)
            .unwrap_or_default();
        match envelope.data {
            Some(data) => {
                if !errors.is_empty() {
                    // Partial success: log and continue with the data.
                    tracing::warn!(
                        op = operation.name,
                        errors = errors.len(),
                        "GraphQL errors alongside partial data"
                    );
                }
                serde_json::from_value(data)
                    .map_err(|error| ApiError::Parse(format!("model mismatch: {error}")))
            }
            None => Err(ApiError::Graphql {
                status: Some(response.status),
                errors,
            }),
        }
    }
}

fn transport_error(error: TransportError) -> ApiError {
    match error {
        TransportError::Timeout => ApiError::Timeout,
        TransportError::Connect(reason) => ApiError::Network(reason),
        TransportError::Body(reason) => ApiError::Network(reason),
        TransportError::Other(reason) => ApiError::Network(reason),
    }
}

/// 0.5 s → 1 s (the ladder continues at 2 s only if the retry count is
/// ever raised) with up to 100 ms of jitter.
fn backoff_delay(retry: u8) -> Duration {
    let base = 0.5 * 2f64.powi(i32::from(retry - 1));
    let mut jitter_bytes = [0u8; 1];
    let jitter_ms = if crate::auth::random_bytes(&mut jitter_bytes).is_ok() {
        u64::from(jitter_bytes[0] % 100)
    } else {
        0
    };
    Duration::from_secs_f64(base) + Duration::from_millis(jitter_ms)
}

// ---------------------------------------------------------------------------
// MediaOps
// ---------------------------------------------------------------------------

/// The season that comes next, as `(season, year)` on AniList's calendar —
/// Winter opens in January — from the machine's clock. The same
/// civil-from-days arithmetic the UI's date rows run, so no date dependency
/// rides along; a clock before the epoch degrades to Winter of 1970, which
/// a real query then corrects.
fn next_season() -> (crate::model::media::MediaSeason, i32) {
    use crate::model::media::MediaSeason;
    const SEASONS: [MediaSeason; 4] = [
        MediaSeason::Winter,
        MediaSeason::Spring,
        MediaSeason::Summer,
        MediaSeason::Fall,
    ];
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i64 / 86_400)
        .unwrap_or(0);
    // Howard Hinnant's civil_from_days, over the unix day count.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    // January opens Winter, so the quarter index walks the seasons in order.
    let index = ((month - 1) / 3) as usize;
    let next = (index + 1) % SEASONS.len();
    let next_year = match next {
        0 => year + 1,
        _ => year,
    };
    (SEASONS[next], next_year)
}

#[async_trait::async_trait]
impl MediaOps for AniList {
    async fn search(
        &self,
        query: SearchQuery,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::media::Media>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::SearchVariables::new(
            query.text, query.kind, page,
        ))
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaPage = self
            .execute(
                Operation::query("Search"),
                crate::queries::media::SEARCH,
                Some(variables),
            )
            .await?;
        crate::convert::media_page(response, page)
    }

    async fn advanced_search(
        &self,
        query: crate::model::media::MediaAdvancedQuery,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::media::Media>>, ApiError> {
        let variables =
            serde_json::to_value(crate::queries::media::AdvancedVariables::new(query, page))
                .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaPage = self
            .execute(
                Operation::query("MediaAdvanced"),
                crate::queries::media::MEDIA_ADVANCED,
                Some(variables),
            )
            .await?;
        crate::convert::media_page(response, page)
    }

    async fn tag_collection(&self) -> Result<Vec<crate::model::media::MediaTag>, ApiError> {
        let response: crate::graph::media::WireMediaTagCollection = self
            .execute(
                Operation::query("MediaTagCollection"),
                crate::queries::media::MEDIA_TAG_COLLECTION,
                None,
            )
            .await?;
        Ok(crate::convert::tag_collection_from_wire(response))
    }

    async fn trending(
        &self,
        kind: crate::model::media::MediaKind,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::media::Media>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::TypedPageVariables {
            kind: kind.wire_name(),
            page: page.page as i32,
            per_page: page.per_page as i32,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaPage = self
            .execute(
                Operation::query("Trending"),
                crate::queries::media::TRENDING,
                Some(variables),
            )
            .await?;
        crate::convert::media_page(response, page)
    }

    async fn popular(
        &self,
        kind: crate::model::media::MediaKind,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::media::Media>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::TypedPageVariables {
            kind: kind.wire_name(),
            page: page.page as i32,
            per_page: page.per_page as i32,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaPage = self
            .execute(
                Operation::query("Popular"),
                crate::queries::media::POPULAR,
                Some(variables),
            )
            .await?;
        crate::convert::media_page(response, page)
    }

    async fn upcoming(
        &self,
        kind: crate::model::media::MediaKind,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::media::Media>>, ApiError> {
        // Anime scopes to the season after this one; manga has no season
        // calendar, so its variables leave the season unset and rank every
        // unreleased manga by popularity.
        let (season, season_year) = match kind {
            crate::model::media::MediaKind::Anime => {
                let (season, year) = next_season();
                (Some(crate::queries::media::season_name(season)), Some(year))
            }
            crate::model::media::MediaKind::Manga => (None, None),
        };
        let variables = serde_json::to_value(crate::queries::media::UpcomingVariables {
            season,
            season_year,
            kind: kind.wire_name(),
            page: page.page as i32,
            per_page: page.per_page as i32,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaPage = self
            .execute(
                Operation::query("Upcoming"),
                crate::queries::media::UPCOMING,
                Some(variables),
            )
            .await?;
        crate::convert::media_page(response, page)
    }

    async fn top_rated(
        &self,
        kind: crate::model::media::MediaKind,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::media::Media>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::TypedPageVariables {
            kind: kind.wire_name(),
            page: page.page as i32,
            per_page: page.per_page as i32,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaPage = self
            .execute(
                Operation::query("TopRated"),
                crate::queries::media::TOP_RATED,
                Some(variables),
            )
            .await?;
        crate::convert::media_page(response, page)
    }

    async fn seasonal(
        &self,
        query: SeasonQuery,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::media::Media>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::SeasonalVariables {
            season: crate::queries::media::season_name(query.season),
            season_year: query.year as i32,
            kind: query.kind.wire_name(),
            page: page.page as i32,
            per_page: page.per_page as i32,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaPage = self
            .execute(
                Operation::query("Seasonal"),
                crate::queries::media::SEASONAL,
                Some(variables),
            )
            .await?;
        crate::convert::media_page(response, page)
    }

    async fn details(
        &self,
        id: crate::model::ids::MediaId,
    ) -> Result<crate::model::media::Media, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::IdVariables {
            id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireMediaResponse = self
            .execute(
                Operation::query("MediaDetails"),
                crate::queries::media::MEDIA_DETAILS,
                Some(variables),
            )
            .await?;
        response
            .media
            .map(crate::convert::media_from_wire)
            .ok_or(ApiError::NotFound)
    }

    async fn media_previews(
        &self,
        ids: &[crate::model::ids::MediaId],
    ) -> Result<Vec<crate::model::media::Media>, ApiError> {
        // `Page.perPage` caps at 50; a document's links normally fit in one
        // request, and larger documents are split at the documented ceiling.
        const BATCH: usize = 50;
        let mut previews = Vec::new();
        for chunk in ids.chunks(BATCH) {
            let variables = serde_json::to_value(crate::queries::media::PreviewVariables {
                ids: chunk.iter().map(|id| i64::from(id.get())).collect(),
            })
            .map_err(|error| ApiError::Config(error.to_string()))?;
            let response: crate::graph::media::WireMediaPage = self
                .execute(
                    Operation::query("MediaPreviews"),
                    crate::queries::media::MEDIA_PREVIEWS,
                    Some(variables),
                )
                .await?;
            let page = crate::model::paging::Page::new(1, BATCH as u32);
            previews.extend(crate::convert::media_page(response, page)?.items);
        }
        Ok(previews)
    }

    async fn airing(
        &self,
        id: crate::model::ids::MediaId,
    ) -> Result<Option<crate::model::airing::NextAiring>, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::IdVariables {
            id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireAiringResponse = self
            .execute(
                Operation::query("Airing"),
                crate::queries::media::AIRING,
                Some(variables),
            )
            .await?;
        Ok(response
            .media
            .and_then(|media| media.next_airing_episode)
            .map(crate::convert::next_airing_from_wire))
    }
}

// ---------------------------------------------------------------------------
// ListOps
// ---------------------------------------------------------------------------

#[async_trait::async_trait]
impl ListOps for AniList {
    async fn collection(
        &self,
        user: UserRef,
        kind: crate::model::media::MediaKind,
    ) -> Result<crate::model::list::MediaListCollection, ApiError> {
        self.collection_chunk(user, kind, 1).await
    }

    async fn collection_chunk(
        &self,
        user: UserRef,
        kind: crate::model::media::MediaKind,
        chunk: u32,
    ) -> Result<crate::model::list::MediaListCollection, ApiError> {
        let (user_id, user_name) = match user {
            UserRef::Id(id) => (Some(i64::from(id.get())), None),
            UserRef::Name(name) => (None, Some(name)),
        };
        let variables = serde_json::to_value(crate::queries::list::CollectionVariables {
            user_id,
            user_name,
            kind: kind.wire_name(),
            chunk: i64::from(chunk),
            per_chunk: crate::queries::list::COLLECTION_PER_CHUNK,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::list::WireCollectionResponse = self
            .execute(
                Operation::query("Collection"),
                crate::queries::list::COLLECTION,
                Some(variables),
            )
            .await?;
        Ok(response
            .media_list_collection
            .map(|collection| crate::convert::collection_from_wire(collection, kind))
            .unwrap_or(crate::model::list::MediaListCollection {
                lists: Vec::new(),
                has_next_chunk: false,
            }))
    }

    async fn save_entry(
        &self,
        entry: crate::model::list::EntryMutation,
    ) -> Result<crate::model::list::MediaListEntry, ApiError> {
        let kind = crate::model::media::MediaKind::Anime;
        let variables = crate::queries::list::save_variables(&entry);
        let response: crate::graph::list::WireSaveEntryResponse = self
            .execute(
                Operation::mutation("SaveEntry"),
                crate::queries::list::SAVE_ENTRY,
                Some(variables),
            )
            .await?;
        crate::convert::save_entry_response(response, kind)
    }

    async fn delete_entry(&self, id: crate::model::ids::ListEntryId) -> Result<(), ApiError> {
        let variables = serde_json::to_value(crate::queries::list::DeleteVariables {
            id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::list::WireDeleteEntryResponse = self
            .execute(
                Operation::mutation("DeleteEntry"),
                crate::queries::list::DELETE_ENTRY,
                Some(variables),
            )
            .await?;
        let deleted = response.delete_media_list_entry.unwrap_or_default();
        crate::convert::require_deleted(deleted, "DeleteMediaListEntry")
    }
}

// ---------------------------------------------------------------------------
// UserOps
// ---------------------------------------------------------------------------

#[async_trait::async_trait]
impl UserOps for AniList {
    async fn startup(
        &self,
        user: crate::model::ids::UserId,
    ) -> Result<crate::ops::StartupBundle, ApiError> {
        let variables = serde_json::to_value(crate::queries::startup::StartupVariables {
            user_id: i64::from(user.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::startup::WireStartupResponse = self
            .execute(
                Operation::query("Startup"),
                crate::queries::startup::STARTUP,
                Some(variables),
            )
            .await?;
        crate::convert::startup_bundle_from_wire(response)
    }

    async fn viewer(&self) -> Result<crate::model::user::Viewer, ApiError> {
        let response: crate::graph::user::WireUserResponse = self
            .execute(
                Operation::query("Viewer"),
                crate::queries::user::VIEWER,
                None,
            )
            .await?;
        response
            .viewer
            .map(crate::convert::viewer_from_wire)
            .ok_or(ApiError::NotFound)
    }

    async fn profile(&self, user: UserRef) -> Result<crate::model::user::User, ApiError> {
        let variables = serde_json::to_value(match user {
            UserRef::Id(id) => crate::queries::user::UserVariables {
                id: Some(i64::from(id.get())),
                name: None,
            },
            UserRef::Name(name) => crate::queries::user::UserVariables {
                id: None,
                name: Some(name),
            },
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::user::WireUserProfileResponse = self
            .execute(
                Operation::query("User"),
                crate::queries::user::USER,
                Some(variables),
            )
            .await?;
        response
            .user
            .map(crate::convert::user_from_wire)
            .ok_or(ApiError::NotFound)
    }

    async fn update_options(
        &self,
        patch: &crate::model::user::UserOptionsPatch,
    ) -> Result<(), ApiError> {
        let variables = serde_json::to_value(crate::queries::user::UpdateUserVariables {
            title_language: patch
                .title_language
                .map(|language| language.wire_name().to_owned()),
            display_adult_content: patch.display_adult_content,
            airing_notifications: patch.airing_notifications,
            score_format: patch
                .score_format
                .map(|format| format.wire_name().to_owned()),
            timezone: patch.timezone.clone(),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::user::WireUpdateUserResponse = self
            .execute(
                Operation::mutation("UpdateUser"),
                crate::queries::user::UPDATE_USER,
                Some(variables),
            )
            .await?;
        crate::convert::require_updated_user(response)
    }

    async fn toggle_follow(&self, id: crate::model::ids::UserId) -> Result<bool, ApiError> {
        let variables = serde_json::to_value(crate::queries::user::FollowVariables {
            user_id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::user::WireFollowResponse = self
            .execute(
                Operation::mutation("ToggleFollow"),
                crate::queries::user::TOGGLE_FOLLOW,
                Some(variables),
            )
            .await?;
        Ok(response
            .toggle_follow
            .and_then(|followed| followed.is_following)
            .unwrap_or(false))
    }
}

// ---------------------------------------------------------------------------
// PeopleOps
// ---------------------------------------------------------------------------

#[async_trait::async_trait]
impl PeopleOps for AniList {
    async fn character(
        &self,
        id: crate::model::ids::CharacterId,
    ) -> Result<crate::model::people::Character, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::IdVariables {
            id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::people::WireCharacterResponse = self
            .execute(
                Operation::query("Character"),
                crate::queries::people::CHARACTER_DETAIL,
                Some(variables),
            )
            .await?;
        response
            .character
            .map(crate::convert::character_from_wire)
            .ok_or(ApiError::NotFound)
    }

    async fn staff(
        &self,
        id: crate::model::ids::StaffId,
    ) -> Result<crate::model::people::Staff, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::IdVariables {
            id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::people::WireStaffResponse = self
            .execute(
                Operation::query("Staff"),
                crate::queries::people::STAFF_DETAIL,
                Some(variables),
            )
            .await?;
        response
            .staff
            .map(crate::convert::staff_detail_from_wire)
            .ok_or(ApiError::NotFound)
    }

    async fn search_characters(
        &self,
        text: &str,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::people::CharacterSummary>>, ApiError>
    {
        let variables = serde_json::to_value(crate::queries::people::PeopleSearchVariables::plain(
            text, page,
        ))
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::people::WireCharacterPage = self
            .execute(
                Operation::query("CharacterSearch"),
                crate::queries::people::CHARACTER_SEARCH,
                Some(variables),
            )
            .await?;
        crate::convert::character_page(response, page)
    }

    async fn search_staff(
        &self,
        text: &str,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::people::StaffSummary>>, ApiError>
    {
        let variables = serde_json::to_value(crate::queries::people::PeopleSearchVariables::plain(
            text, page,
        ))
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::people::WireStaffPage = self
            .execute(
                Operation::query("StaffSearch"),
                crate::queries::people::STAFF_SEARCH,
                Some(variables),
            )
            .await?;
        crate::convert::staff_page(response, page)
    }

    async fn search_characters_birthday(
        &self,
        text: &str,
        birthday: bool,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::people::CharacterSummary>>, ApiError>
    {
        let variables = serde_json::to_value(
            crate::queries::people::PeopleSearchVariables::birthday(text, birthday, page),
        )
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::people::WireCharacterPage = self
            .execute(
                Operation::query("CharacterSearch"),
                crate::queries::people::CHARACTER_SEARCH,
                Some(variables),
            )
            .await?;
        crate::convert::character_page(response, page)
    }

    async fn search_staff_birthday(
        &self,
        text: &str,
        birthday: bool,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::people::StaffSummary>>, ApiError>
    {
        let variables = serde_json::to_value(
            crate::queries::people::PeopleSearchVariables::birthday(text, birthday, page),
        )
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::people::WireStaffPage = self
            .execute(
                Operation::query("StaffSearch"),
                crate::queries::people::STAFF_SEARCH,
                Some(variables),
            )
            .await?;
        crate::convert::staff_page(response, page)
    }

    async fn search_users(
        &self,
        text: &str,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::activity::UserSummary>>, ApiError>
    {
        let variables = serde_json::to_value(crate::queries::people::PeopleSearchVariables::plain(
            text, page,
        ))
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::people::WireUserPage = self
            .execute(
                Operation::query("UserSearch"),
                crate::queries::people::USER_SEARCH,
                Some(variables),
            )
            .await?;
        crate::convert::user_page(response, page)
    }
}

// ---------------------------------------------------------------------------
// ActivityOps
// ---------------------------------------------------------------------------

#[async_trait::async_trait]
impl ActivityOps for AniList {
    async fn feed(
        &self,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::activity::Activity>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::activity::FeedVariables {
            page: page.page as i32,
            per_page: page.per_page as i32,
            user_id: None,
            is_following: None,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::activity::WireActivityPage = self
            .execute(
                Operation::query("ActivityFeed"),
                crate::queries::activity::ACTIVITY_FEED,
                Some(variables),
            )
            .await?;
        crate::convert::activity_page(response, page)
    }

    async fn user_feed(
        &self,
        user: crate::model::ids::UserId,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::activity::Activity>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::activity::FeedVariables {
            page: page.page as i32,
            per_page: page.per_page as i32,
            user_id: Some(i64::from(user.get())),
            is_following: None,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::activity::WireActivityPage = self
            .execute(
                Operation::query("ActivityFeed"),
                crate::queries::activity::ACTIVITY_FEED,
                Some(variables),
            )
            .await?;
        crate::convert::activity_page(response, page)
    }

    async fn scoped_feed(
        &self,
        is_following: Option<bool>,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::activity::Activity>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::activity::FeedVariables {
            page: page.page as i32,
            per_page: page.per_page as i32,
            user_id: None,
            is_following,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::activity::WireActivityPage = self
            .execute(
                Operation::query("ActivityFeed"),
                crate::queries::activity::ACTIVITY_FEED,
                Some(variables),
            )
            .await?;
        crate::convert::activity_page(response, page)
    }

    async fn media_activity(
        &self,
        media: crate::model::ids::MediaId,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::activity::Activity>>, ApiError> {
        let variables = serde_json::to_value(crate::queries::activity::MediaActivityVariables {
            media_id: i64::from(media.get()),
            page: page.page as i32,
            per_page: page.per_page as i32,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::activity::WireActivityPage = self
            .execute(
                Operation::query("MediaActivity"),
                crate::queries::activity::MEDIA_ACTIVITY,
                Some(variables),
            )
            .await?;
        crate::convert::activity_page(response, page)
    }

    async fn post_text(&self, body: String) -> Result<crate::model::activity::Activity, ApiError> {
        let variables =
            serde_json::to_value(crate::queries::activity::TextVariables { text: body.clone() })
                .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::activity::WireSaveTextActivityResponse = self
            .execute(
                Operation::mutation("SaveTextActivity"),
                crate::queries::activity::SAVE_TEXT_ACTIVITY,
                Some(variables),
            )
            .await?;
        crate::convert::saved_text_activity(response.save_text_activity.unwrap_or_default(), body)
    }

    async fn delete(&self, id: crate::model::ids::ActivityId) -> Result<(), ApiError> {
        let variables = serde_json::to_value(crate::queries::activity::ActivityIdVariables {
            id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::activity::WireActivityDeletedResponse = self
            .execute(
                Operation::mutation("DeleteActivity"),
                crate::queries::activity::DELETE_ACTIVITY,
                Some(variables),
            )
            .await?;
        crate::convert::require_deleted(
            response.delete_activity.unwrap_or_default(),
            "DeleteActivity",
        )
    }

    async fn toggle_like(
        &self,
        id: crate::model::ids::ActivityId,
    ) -> Result<crate::model::activity::ActivityLikeEcho, ApiError> {
        let variables = serde_json::to_value(crate::queries::activity::LikeVariables {
            id: i64::from(id.get()),
            kind: "ACTIVITY",
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::activity::WireToggleLikeResponse = self
            .execute(
                Operation::mutation("ToggleLike"),
                crate::queries::activity::TOGGLE_LIKE,
                Some(variables),
            )
            .await?;
        crate::convert::like_echo(response)
    }
}

// ---------------------------------------------------------------------------
// ReviewOps
// ---------------------------------------------------------------------------

#[async_trait::async_trait]
impl ReviewOps for AniList {
    async fn review(
        &self,
        id: crate::model::ids::ReviewId,
    ) -> Result<crate::model::media::ReviewFull, ApiError> {
        let variables = serde_json::to_value(crate::queries::media::IdVariables {
            id: i64::from(id.get()),
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::media::WireReviewResponse = self
            .execute(
                Operation::query("ReviewPage"),
                crate::queries::media::REVIEW_PAGE,
                Some(variables),
            )
            .await?;
        response
            .review
            .map(crate::convert::review_full_from_wire)
            .ok_or(ApiError::NotFound)
    }
}

// ---------------------------------------------------------------------------
// NotifyOps
// ---------------------------------------------------------------------------

#[async_trait::async_trait]
impl NotifyOps for AniList {
    async fn notifications(
        &self,
        page: crate::model::paging::Page,
    ) -> Result<crate::model::paging::Paged<Vec<crate::model::notify::Notification>>, ApiError>
    {
        let variables = serde_json::to_value(crate::queries::notify::PageVariables {
            page: page.page as i32,
            per_page: page.per_page as i32,
        })
        .map_err(|error| ApiError::Config(error.to_string()))?;
        let response: crate::graph::notify::WireNotificationPage = self
            .execute(
                Operation::query("Notifications"),
                crate::queries::notify::NOTIFICATIONS,
                Some(variables),
            )
            .await?;
        crate::convert::notification_page(response, page)
    }

    async fn reset_unread_count(&self) -> Result<(), ApiError> {
        // Deliberately a query: the API's only documented reset is the
        // `resetNotificationCount` argument. The response body is ignored.
        let _: crate::graph::notify::WireNotificationPage = self
            .execute(
                Operation::query("ResetUnreadCount"),
                crate::queries::notify::RESET_UNREAD,
                None,
            )
            .await?;
        Ok(())
    }
}
