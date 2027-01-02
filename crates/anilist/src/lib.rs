//! AniList GraphQL client crate.
//!
//! Owns: transport abstraction + reqwest implementation, the request
//! pipeline (throttle → send → classify → envelope parse → convert),
//! retry/rate-limit policy, OAuth (Authorization Code Grant) flow with
//! fixed-loopback relay and manual paste, token storage (keyring with file
//! fallback), the model layer, and the model-level [`cache::Cache`] seam.
//!
//! Layering rules enforced by the workspace dependency matrix:
//! - this crate must not depend on GPUI, storage, state, or views;
//! - `storage` must not depend on this crate; `state` bridges them via the
//!   [`cache::Cache`] trait;
//! - no `reqwest` type escapes this crate's public API except
//!   [`transport::ReqwestTransport`] construction helpers;
//! - access tokens never reach `Debug`/`Display`/logs.

pub mod auth;
pub mod cache;
pub mod error;
pub mod model;
pub mod ops;
pub mod throttle;
pub mod token;
pub mod transport;

pub(crate) mod client;
pub(crate) mod convert;
pub(crate) mod graph;
pub(crate) mod queries;

pub use auth::{
    AUTHORIZE_URL, AuthBegin, AuthConfig, AuthError, AuthFlow, AuthorizationCode, ClientSecret,
    LoopbackRelay, PIN_REDIRECT_URI, PastedAuth, REDIRECT_URI, RedirectMode, TOKEN_URL,
    TokenBundle,
};
pub use cache::{
    Cache, CacheError, Cached, CachedMedia, FieldsHash, decode_media, decode_viewer,
    encode_custom_lists, encode_media, encode_title, encode_viewer, fuzzy_date_from_db,
    fuzzy_date_to_db,
};
pub use client::{AniList, Config, ENDPOINT, Operation, OperationKind, TokenSource};
pub use error::{ApiError, ErrorLocation, GraphqlError, ValidationIssue};
pub use model::*;
pub use ops::{
    ActivityOps, ListOps, MediaOps, NotifyOps, PeopleOps, ReviewOps, SearchQuery, SeasonQuery,
    StartupBundle, UserOps, UserRef,
};
pub use throttle::{RateLimitConfig, RateLimitSnapshot, RateLimiter};
pub use token::{
    FileStore, KeyringStore, SecretToken, StoreKind, TokenError, TokenRecord, TokenStore,
    TokenVault,
};
pub use transport::{HttpRequest, HttpResponse, ReqwestTransport, Transport, TransportError};
