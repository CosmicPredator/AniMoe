//! OAuth (Authorization Code Grant) flow, fixed-loopback relay and manual
//! paste.
//!
//! Verified contract notes (docs.anilist.co, fetched 2026-12-24):
//! - Authorize URL sends `client_id`, `redirect_uri`, `response_type=code`
//!   and `state`. The redirect URI must **exactly match** the URI registered
//!   in AniList application settings; this app uses the fixed
//!   `http://localhost:2013/callback` ([`REDIRECT_URI`]) by default.
//! - The authorization code arrives in the redirect **query string** — no
//!   JS, no fragment relay. The loopback listener answers the browser with
//!   a static "You can close this tab." page.
//! - The code is exchanged at [`TOKEN_URL`] through a direct [`Transport`]
//!   POST with a JSON body (`grant_type`, `client_id`, `client_secret`,
//!   `redirect_uri`, `code`) — deliberately outside the GraphQL pipeline, so
//!   no retry policy, rate limiter or `Authorization` header touches it. A
//!   retried exchange would burn the single-use code.
//! - The exchange response documents only `access_token` (a JWT). The other
//!   fields (`token_type`, `expires_in`, `expires`, `refresh_token`) are
//!   parsed tolerantly. `expires_at` precedence: absolute `expires` →
//!   `now + expires_in` → JWT `exp` claim; none → the token is rejected.
//!   Refresh tokens are not supported by AniList: parsed and discarded.
//! - `state` is not documented by AniList; we send it and validate whenever
//!   it is echoed back. The relay flow is single-use.
//! - Secrets: [`ClientSecret`] (the exchange credential) and
//!   [`SecretToken`](crate::token::SecretToken) zeroize on drop and redact
//!   in `Debug`/`Display`. `HttpRequest`/`HttpResponse` `Debug` redact
//!   bodies and `Authorization` headers, so a secret-bearing exchange body
//!   can never reach a log; the tracing sink additionally scrubs
//!   `client_secret=` / `code=` markers (defense in depth).
//! - The client secret lives in a desktop binary and is therefore readable
//!   by any same-user process — an accepted, documented trade-off (compiled
//!   in from the local `crates/app/src/credential.rs`, validated by the
//!   app's `build.rs`); it is never persisted and never logged.

use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use socket2::{Domain, Protocol, Socket, Type};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::model::ids::UserId;
use crate::token::SecretToken;
use crate::transport::{HttpRequest, Transport, TransportError};

pub const AUTHORIZE_URL: &str = "https://anilist.co/api/v2/oauth/authorize";
pub const TOKEN_URL: &str = "https://anilist.co/api/v2/oauth/token";
pub const PIN_REDIRECT_URI: &str = "https://anilist.co/api/v2/oauth/pin";

/// The fixed redirect this app uses. Register **exactly** this URI in the
/// AniList developer settings; the authorize request sends it byte-for-byte.
pub const REDIRECT_URI: &str = "http://localhost:2013/callback";

/// How the redirect URI is chosen for a sign-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedirectMode {
    /// The registered URI, sent byte-for-byte and bound on its port. Default.
    Fixed(String),
    /// Opt-in: bind `127.0.0.1:0` per attempt; URI is
    /// `http://localhost:{port}/callback`. Requires AniList to accept a port
    /// variant — verify before relying on it. NOT the default.
    DynamicLocalhost,
}

impl Default for RedirectMode {
    fn default() -> Self {
        Self::Fixed(REDIRECT_URI.to_string())
    }
}

/// The token-exchange credential. Zeroizes on drop and redacts in
/// `Debug`/`Display`; deliberately not `Serialize`/`Deserialize`, so it can
/// never be persisted or serialized by accident.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct ClientSecret(String);

impl ClientSecret {
    pub fn new(secret: String) -> Self {
        Self(secret)
    }

    /// The only accessor for the raw value; callers must not log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ClientSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl fmt::Display for ClientSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Auth configuration; the redirect URI must exactly match the URI
/// registered in the AniList developer settings.
#[derive(Clone)]
pub struct AuthConfig {
    pub client_id: String,
    pub client_secret: ClientSecret,
    pub redirect: RedirectMode,
    pub callback_timeout: Duration,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            client_secret: ClientSecret::new(String::new()),
            redirect: RedirectMode::default(),
            callback_timeout: Duration::from_secs(300),
        }
    }
}

impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthConfig")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &(if self.client_secret.expose().trim().is_empty() {
                    "[unset]"
                } else {
                    "[configured]"
                }),
            )
            .field("redirect", &self.redirect)
            .field("callback_timeout", &self.callback_timeout)
            .finish()
    }
}

/// Errors surfaced by the auth flow.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("client id is not configured")]
    MissingClientId,
    #[error("client secret is not configured")]
    MissingClientSecret,
    #[error("invalid redirect URI: {0}")]
    RedirectUri(String),
    #[error("cannot bind loopback relay: {0}")]
    Bind(std::io::Error),
    #[error("timed out waiting for browser callback")]
    Timeout,
    #[error("state mismatch")]
    StateMismatch,
    #[error("authorization was denied: {0}")]
    Denied(String),
    #[error("the redirect carried no authorization code")]
    CodeMissing,
    #[error("token exchange failed: {0}")]
    ExchangeTransport(String),
    #[error("token exchange was rejected ({status}): {detail}")]
    ExchangeFailed { status: u16, detail: String },
    #[error("missing access token")]
    MissingToken,
    #[error("invalid token: {0}")]
    InvalidToken(String),
    #[error("manual paste is required for this redirect mode")]
    ManualPasteRequired,
    #[error("authorization was cancelled")]
    Cancelled,
}

/// A bundle extracted from the exchange/relay/paste path.
#[derive(Clone, Debug)]
pub struct TokenBundle {
    pub access_token: SecretToken,
    pub expires_at: u64,
    pub token_type: Option<String>,
    /// JWT `sub` claim when present (verify live).
    pub user_id: Option<UserId>,
}

/// An authorization code as issued by the redirect, with the exact redirect
/// URI it was issued for; both are reused verbatim in the exchange. `Debug`
/// is safe: the code is redacted.
#[derive(Debug)]
pub struct AuthorizationCode {
    pub code: ClientSecret,
    pub redirect_uri: String,
}

/// Loopback relay: a plaintext HTTP/1.1 responder on the fixed registered
/// port. Deliberately minimal — one or two listeners, one route, no
/// axum/hyper, every response `Cache-Control: no-store`. The optional second
/// listener serves `[::1]` so a browser resolving `localhost` to IPv6 still
/// reaches the relay.
pub struct LoopbackRelay {
    listener: std::net::TcpListener,
    listener6: Option<std::net::TcpListener>,
    addr: SocketAddr,
    callback_path: String,
    expected_state: String,
}

impl LoopbackRelay {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }
}

/// The first step of a sign-in: open this URL, then either await the relay
/// or ask the user to paste the token or code (pin mode).
pub struct AuthBegin {
    pub url: String,
    /// The exact redirect URI string sent in the authorize request.
    pub redirect_uri: String,
    pub state: String,
    /// `None` only for non-loopback/pin redirects (paste-only).
    pub relay: Option<LoopbackRelay>,
    callback_timeout: Duration,
}

impl AuthBegin {
    /// For loopback: serves the callback route until one redirect arrives,
    /// answers "You can close this tab.", and returns the code — which is in
    /// the QUERY STRING; no JS is involved.
    /// For pin mode (no relay): the UI must use `AuthFlow::parse_pasted`.
    pub async fn wait(self) -> Result<AuthorizationCode, AuthError> {
        let relay = match self.relay {
            Some(relay) => relay,
            None => return Err(AuthError::ManualPasteRequired),
        };
        wait_for_code(relay, self.redirect_uri, self.callback_timeout).await
    }
}

/// The interactive part of the Authorization Code Grant flow.
#[derive(Clone)]
pub struct AuthFlow {
    config: AuthConfig,
    transport: Arc<dyn Transport>,
    last_state: Arc<Mutex<Option<String>>>,
}

impl AuthFlow {
    pub fn new(config: AuthConfig, transport: Arc<dyn Transport>) -> Self {
        Self {
            config,
            transport,
            last_state: Arc::new(Mutex::new(None)),
        }
    }

    /// True when a client id **and** a client secret are configured, so a
    /// browser sign-in can start. The paste flow needs neither and works
    /// either way.
    pub fn configured(&self) -> bool {
        !self.config.client_id.trim().is_empty()
            && !self.config.client_secret.expose().trim().is_empty()
    }

    /// Builds the authorize URL and, for loopback redirect URIs, binds the
    /// fixed relay. Blank credentials fail before any bind; an occupied
    /// fixed port surfaces as an honest [`AuthError::Bind`] (the user frees
    /// the port or changes `REDIRECT_URI` in `credential.rs`) — never a
    /// silent fallback.
    pub fn begin(&self) -> Result<AuthBegin, AuthError> {
        if self.config.client_id.trim().is_empty() {
            return Err(AuthError::MissingClientId);
        }
        if self.config.client_secret.expose().trim().is_empty() {
            return Err(AuthError::MissingClientSecret);
        }

        // Bind the relay before building the URL, so a bind failure is
        // returned instead of a browser window pointed at a dead relay.
        let (redirect_uri, relay) = match &self.config.redirect {
            RedirectMode::Fixed(uri) => {
                let parsed = url::Url::parse(uri)
                    .map_err(|error| AuthError::RedirectUri(error.to_string()))?;
                if is_loopback_http(&parsed) {
                    // Send the configured string byte-for-byte — never a
                    // re-serialized `Url`.
                    let port = parsed.port_or_known_default().unwrap_or(80);
                    let callback_path = parsed.path().trim_end_matches('/');
                    let dual_stack = parsed.host_str() == Some("localhost");
                    let relay =
                        bind_relay(port, callback_path, dual_stack).map_err(AuthError::Bind)?;
                    (uri.clone(), Some(relay))
                } else {
                    // Non-loopback (e.g. the Auth Pin URI): paste-only.
                    (uri.clone(), None)
                }
            }
            RedirectMode::DynamicLocalhost => {
                let relay = bind_relay(0, "/callback", true).map_err(AuthError::Bind)?;
                let port = relay.addr.port();
                (format!("http://localhost:{port}/callback"), Some(relay))
            }
        };

        let state = random_state();
        if let Ok(mut slot) = self.last_state.lock() {
            *slot = Some(state.clone());
        }
        let relay = relay.map(|mut relay| {
            relay.expected_state = state.clone();
            relay
        });

        let mut authorize =
            url::Url::parse(AUTHORIZE_URL).expect("hard-coded authorize URL parses");
        authorize
            .query_pairs_mut()
            .append_pair("client_id", &self.config.client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("state", &state);

        Ok(AuthBegin {
            url: authorize.to_string(),
            redirect_uri,
            state,
            relay,
            callback_timeout: self.config.callback_timeout,
        })
    }

    /// Exchanges an authorization code for a token at [`TOKEN_URL`], via the
    /// injected [`Transport`] — not the GraphQL pipeline: no retry policy, no
    /// rate limiter, no `Authorization` header, no redirect forwarding.
    pub async fn exchange(&self, code: &AuthorizationCode) -> Result<TokenBundle, AuthError> {
        if self.config.client_id.trim().is_empty() {
            return Err(AuthError::MissingClientId);
        }
        if self.config.client_secret.expose().trim().is_empty() {
            return Err(AuthError::MissingClientSecret);
        }

        let (headers, body) = exchange_body(
            &self.config.client_id,
            self.config.client_secret.expose(),
            &code.redirect_uri,
            code.code.expose(),
        );
        let request = HttpRequest {
            url: TOKEN_URL.to_string(),
            headers,
            body,
        };
        tracing::debug!("requesting token exchange");

        let response = self
            .transport
            .send(request)
            .await
            .map_err(|error| AuthError::ExchangeTransport(describe_transport_error(error)))?;

        if response.status != 200 {
            return Err(AuthError::ExchangeFailed {
                status: response.status,
                detail: exchange_error_detail(&response.body),
            });
        }

        let text = std::str::from_utf8(&response.body).map_err(|_| AuthError::ExchangeFailed {
            status: 200,
            detail: "response was not the documented token object".to_string(),
        })?;
        let parsed: TokenResponse =
            serde_json::from_str(text).map_err(|_| AuthError::ExchangeFailed {
                status: 200,
                detail: "response was not the documented token object".to_string(),
            })?;

        if parsed.refresh_token.is_some() {
            tracing::debug!("token endpoint returned a refresh token; unsupported; ignored");
        }

        let claims = decode_jwt_payload(&parsed.access_token).unwrap_or_default();
        let expires_at = if let Some(expires) = parsed.expires {
            expires
        } else if let Some(seconds) = parsed.expires_in {
            now_unix() + seconds
        } else if let Some(exp) = claims.get("exp").and_then(claim_as_u64) {
            exp
        } else {
            return Err(AuthError::InvalidToken("missing expiration".to_string()));
        };
        let token_type = Some(
            parsed
                .token_type
                .filter(|kind| !kind.trim().is_empty())
                .unwrap_or_else(|| "Bearer".to_string()),
        );

        Ok(TokenBundle {
            access_token: SecretToken::new(parsed.access_token),
            expires_at,
            token_type,
            user_id: claim_user_id(&claims),
        })
    }

    /// Parses a pasted authorization result: a full redirect URL, the bare
    /// parameter list (`access_token=...` or `code=...`), or a raw JWT.
    /// Validates `state` when a `begin()` preceded and the input echoes one.
    pub fn parse_pasted(&self, input: &str) -> Result<PastedAuth, AuthError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(AuthError::MissingToken);
        }
        let expected_state = self.last_state.lock().ok().and_then(|slot| slot.clone());

        let pairs = extract_pairs(input);
        if let Some(pairs) = &pairs {
            if let Some(token) = param(pairs, "access_token") {
                if token.trim().is_empty() {
                    return Err(AuthError::MissingToken);
                }
                check_state(pairs, expected_state.as_deref())?;
                let expires_in = param(pairs, "expires_in");
                let bundle = build_bundle(token, expires_in)?;
                return Ok(PastedAuth::Token(bundle));
            }
            if let Some(code) = param(pairs, "code") {
                if code.trim().is_empty() {
                    return Err(AuthError::MissingToken);
                }
                check_state(pairs, expected_state.as_deref())?;
                return Ok(PastedAuth::Code(AuthorizationCode {
                    code: ClientSecret::new(code),
                    redirect_uri: self.paste_redirect_uri()?,
                }));
            }
            // Parameters, but nothing this flow can use.
            return Err(AuthError::MissingToken);
        }

        // Raw JWT: no parameters at all.
        decode_jwt_payload(input)?;
        let bundle = build_bundle(input.to_string(), None)?;
        Ok(PastedAuth::Token(bundle))
    }

    /// The redirect URI a pasted code was issued for: the configured fixed
    /// URI. `DynamicLocalhost` cannot support pasted codes — the URI bound at
    /// `begin()` (ephemeral port included) is not knowable at paste time.
    fn paste_redirect_uri(&self) -> Result<String, AuthError> {
        match &self.config.redirect {
            RedirectMode::Fixed(uri) => Ok(uri.clone()),
            RedirectMode::DynamicLocalhost => Err(AuthError::ManualPasteRequired),
        }
    }
}

/// OAuth (Authorization Code Grant) — result of a pasted authorization.
#[derive(Debug)]
pub enum PastedAuth {
    Token(TokenBundle),
    Code(AuthorizationCode),
}

/// True for `http://127.0.0.1[:port]/...` and `http://localhost[:port]/...`.
fn is_loopback_http(redirect: &url::Url) -> bool {
    redirect.scheme() == "http"
        && matches!(redirect.host_str(), Some("127.0.0.1") | Some("localhost"))
}

/// Binds the loopback relay on `127.0.0.1:{port}` and, best-effort, on
/// `[::1]:{port}` so a browser resolving `localhost` to IPv6 still reaches
/// it. Port 0 lets the OS pick (opt-in dynamic mode).
fn bind_relay(
    port: u16,
    callback_path: &str,
    dual_stack: bool,
) -> Result<LoopbackRelay, std::io::Error> {
    let listener = bind_reuse((std::net::Ipv4Addr::LOCALHOST, port).into())?;
    let addr = listener.local_addr()?;
    let listener6 = if dual_stack {
        match bind_reuse((std::net::Ipv6Addr::LOCALHOST, addr.port()).into()) {
            Ok(listener) => Some(listener),
            Err(error) => {
                tracing::debug!(error = %error, "ipv6 relay bind unavailable; ipv4 only");
                None
            }
        }
    } else {
        None
    };
    tracing::info!(%addr, "loopback auth relay bound");
    Ok(LoopbackRelay {
        listener,
        listener6,
        addr,
        callback_path: callback_path.trim_end_matches('/').to_string(),
        expected_state: String::new(),
    })
}

/// Binds a TCP listener with `SO_REUSEADDR` set first: rebinding the fixed
/// relay port right after a served callback must succeed even though the
/// browser-side socket the server closed first still sits in TIME_WAIT on
/// that port for a while.
fn bind_reuse(addr: std::net::SocketAddr) -> Result<std::net::TcpListener, std::io::Error> {
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    socket.set_reuse_address(true)?;
    socket.bind(&addr.into())?;
    socket.listen(128)?;
    Ok(socket.into())
}

/// Serves the relay until a valid callback GET arrives or the timeout
/// expires. Single-use: returns on the first callback request (valid or not).
/// Only the route, method and outcome are logged — never the query string,
/// which carries the code and state.
async fn wait_for_code(
    relay: LoopbackRelay,
    redirect_uri: String,
    timeout: Duration,
) -> Result<AuthorizationCode, AuthError> {
    relay
        .listener
        .set_nonblocking(true)
        .map_err(AuthError::Bind)?;
    let listener4 = tokio::net::TcpListener::from_std(relay.listener)
        .map_err(|error| AuthError::Bind(std::io::Error::other(error.to_string())))?;
    let listener6 = match relay.listener6 {
        Some(listener) => {
            listener.set_nonblocking(true).map_err(AuthError::Bind)?;
            Some(
                tokio::net::TcpListener::from_std(listener)
                    .map_err(|error| AuthError::Bind(std::io::Error::other(error.to_string())))?,
            )
        }
        None => None,
    };

    let deadline = tokio::time::Instant::now() + timeout;
    let callback_path = relay.callback_path;
    loop {
        let accepted = async {
            match &listener6 {
                Some(listener6) => {
                    tokio::select! {
                        biased;
                        accepted = listener4.accept() => accepted,
                        accepted = listener6.accept() => accepted,
                    }
                }
                None => listener4.accept().await,
            }
        };
        let (mut stream, _peer) = match tokio::time::timeout_at(deadline, accepted).await {
            Ok(Ok(accepted)) => accepted,
            Ok(Err(error)) => {
                tracing::warn!(error = %error, "relay accept failed");
                continue;
            }
            Err(_) => return Err(AuthError::Timeout),
        };

        let request = read_http_request(&mut stream).await;
        let (method, path, _body) = match request {
            Ok(parts) => parts,
            Err(error) => {
                tracing::warn!(error = %error, "malformed relay request");
                continue;
            }
        };

        let (route, query) = match path.split_once('?') {
            Some((route, query)) => (route.to_string(), Some(query.to_string())),
            None => (path.clone(), None),
        };
        if method != "GET" || route != callback_path {
            let _ =
                write_response(&mut stream, 404, "text/plain; charset=utf-8", "not found").await;
            continue;
        }

        let outcome = match query.map(|query| parse_query_pairs(&query)) {
            None => Err(AuthError::CodeMissing),
            Some(pairs) => callback_code(&pairs, &relay.expected_state),
        };
        tracing::debug!(
            %method,
            route = %route,
            accepted = outcome.is_ok(),
            "relay callback served"
        );
        let _ = write_response(
            &mut stream,
            if outcome.is_ok() { 200 } else { 400 },
            "text/html; charset=utf-8",
            if outcome.is_ok() {
                CALLBACK_PAGE
            } else {
                ERROR_PAGE
            },
        )
        .await;
        return outcome.map(|code| AuthorizationCode {
            code: ClientSecret::new(code),
            redirect_uri,
        });
    }
}

/// Extracts the authorization code from callback query pairs, validating the
/// echoed `state` opportunistically (AniList does not document it).
fn callback_code(pairs: &[(String, String)], expected_state: &str) -> Result<String, AuthError> {
    if let Some(error) = param(pairs, "error") {
        return Err(match error.as_str() {
            "access_denied" => AuthError::Cancelled,
            other => AuthError::Denied(other.to_string()),
        });
    }
    let code = param(pairs, "code")
        .filter(|code| !code.trim().is_empty())
        .ok_or(AuthError::CodeMissing)?;
    match param(pairs, "state") {
        Some(state) if state != expected_state => return Err(AuthError::StateMismatch),
        Some(_) => {}
        None => tracing::debug!("relay callback carried no state; accepted"),
    }
    Ok(code)
}

const CALLBACK_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>AniList sign-in</title></head><body><p>You can close this tab.</p></body></html>";

const ERROR_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>AniList sign-in</title></head><body><p>Sign-in failed. You can close this tab and try again.</p></body></html>";

/// Reads one HTTP/1.1 request (headers + Content-Length body). Small,
/// loopback-only; no chunked encoding support.
async fn read_http_request(
    stream: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
) -> Result<(String, String, Vec<u8>), std::io::Error> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut buffer: Vec<u8> = Vec::with_capacity(1024);
    let mut chunk = [0u8; 512];
    let header_end;
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "connection closed before headers",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_header_end(&buffer) {
            header_end = position;
            break;
        }
        if buffer.len() > 16 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "request headers too large",
            ));
        }
    }

    let header_text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or("/").to_string();

    let content_length = header_text
        .to_ascii_lowercase()
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > 16 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "request body too large",
        ));
    }

    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < content_length {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(content_length);
    let _ = stream.flush().await;
    Ok((method, path, body))
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// Writes an HTTP/1.1 response with `Cache-Control: no-store`.
async fn write_response(
    stream: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    status: u16,
    content_type: &str,
    body: &str,
) -> Result<(), std::io::Error> {
    use tokio::io::AsyncWriteExt;
    let response = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        match status {
            200 => "OK",
            400 => "Bad Request",
            404 => "Not Found",
            _ => "Error",
        },
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    stream.shutdown().await?;
    Ok(())
}

fn parse_query_pairs(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let mut parts = pair.splitn(2, '=');
            let key = percent_decode(parts.next().unwrap_or_default());
            let value = percent_decode(parts.next().unwrap_or_default());
            (key, value)
        })
        .collect()
}

fn param(pairs: &[(String, String)], key: &str) -> Option<String> {
    pairs
        .iter()
        .find(|(pair_key, _)| pair_key == key)
        .map(|(_, value)| value.clone())
}

fn percent_decode(text: &str) -> String {
    let replaced = text.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                if let Ok(value) = u8::from_str_radix(hex, 16) {
                    out.push(value);
                    index += 3;
                    continue;
                }
                out.push(bytes[index]);
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits an authorization result into `key=value` pairs. Accepts a full URL
/// (query or fragment), or a bare parameter list (`access_token=...`,
/// `code=...`). `None` means "no parameters" — a raw JWT.
fn extract_pairs(input: &str) -> Option<Vec<(String, String)>> {
    if input.contains("access_token=") || input.contains("code=") {
        // Take everything after the last '?' or '#' separator, whichever
        // starts the parameter list.
        let start = input.rfind(['?', '#']).map(|index| index + 1).unwrap_or(0);
        return Some(parse_query_pairs(&input[start..]));
    }
    if input.starts_with("http")
        && let Some(index) = input.find('#')
        && !input[index + 1..].is_empty()
    {
        return Some(parse_query_pairs(&input[index + 1..]));
    }
    None
}

/// Validates an echoed `state` against the one a preceding `begin()` stored.
/// A missing echo is tolerated (AniList does not document `state`).
fn check_state(pairs: &[(String, String)], expected: Option<&str>) -> Result<(), AuthError> {
    if let Some(state) = param(pairs, "state")
        && expected != Some(state.as_str())
    {
        return Err(AuthError::StateMismatch);
    }
    Ok(())
}

/// Builds a [`TokenBundle`] from a token string plus optional `expires_in`.
///
/// Expiry policy: `expires_in` wins; otherwise the JWT `exp` claim; if
/// neither exists the token is rejected rather than guessed.
fn build_bundle(token: String, expires_in: Option<String>) -> Result<TokenBundle, AuthError> {
    let claims = decode_jwt_payload(&token).unwrap_or_default();
    let expires_at = if let Some(seconds) = expires_in
        .as_deref()
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        now_unix() + seconds
    } else if let Some(exp) = claims.get("exp").and_then(claim_as_u64) {
        exp
    } else {
        return Err(AuthError::InvalidToken("missing expiration".to_string()));
    };

    let user_id = claim_user_id(&claims);

    Ok(TokenBundle {
        access_token: SecretToken::new(token),
        expires_at,
        token_type: Some("Bearer".to_string()),
        user_id,
    })
}

/// The one place that decides how the token exchange body is encoded. JSON
/// is the primary documented sample; if a live endpoint rejects it with a
/// 400/415, flip the encoding here.
fn exchange_body(
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code: &str,
) -> (Vec<(String, String)>, Vec<u8>) {
    let body = serde_json::json!({
        "grant_type": "authorization_code",
        "client_id": client_id,
        "client_secret": client_secret,
        "redirect_uri": redirect_uri,
        "code": code,
    });
    (
        vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "application/json".to_string()),
            (
                "User-Agent".to_string(),
                concat!("AniMoe/", env!("CARGO_PKG_VERSION")).to_string(),
            ),
        ],
        body.to_string().into_bytes(),
    )
}

/// The exchange response, parsed tolerantly: only `access_token` is
/// documented upstream. `refresh_token` is read as presence-only and its
/// value is dropped — AniList does not support refresh tokens.
#[derive(serde::Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    token_type: Option<String>,
    /// Relative seconds, if sent.
    #[serde(default)]
    expires_in: Option<u64>,
    /// Absolute unix seconds, if sent.
    #[serde(default)]
    expires: Option<u64>,
    #[serde(default)]
    refresh_token: Option<serde_json::Value>,
}

/// Builds the sanitized detail for a rejected exchange: the documented
/// error fields when the body is JSON, a byte count otherwise. Never the raw
/// body, the client secret, or the code.
fn exchange_error_detail(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let detail = match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(value @ serde_json::Value::Object(_)) => {
            let error = value
                .get("error")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("rejected");
            let description = value
                .get("error_description")
                .or_else(|| value.get("message"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if description.is_empty() {
                error.to_string()
            } else {
                format!("{error}: {description}")
            }
        }
        _ => format!("non-JSON body ({} bytes)", body.len()),
    };
    truncate_detail(&detail)
}

/// Describes a transport-level failure without ever carrying request data.
fn describe_transport_error(error: TransportError) -> String {
    let detail = match error {
        TransportError::Timeout => "request timed out".to_string(),
        TransportError::Connect(detail) => format!("connection failed: {detail}"),
        TransportError::Body(detail) => format!("response transfer failed: {detail}"),
        TransportError::Other(detail) => detail,
    };
    truncate_detail(&detail)
}

fn truncate_detail(detail: &str) -> String {
    if detail.len() <= 200 {
        detail.to_string()
    } else {
        let mut end = 200;
        while !detail.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &detail[..end])
    }
}

fn claim_as_u64(value: &serde_json::Value) -> Option<u64> {
    match value {
        serde_json::Value::Number(number) => number.as_u64(),
        serde_json::Value::String(text) => text.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn claim_user_id(claims: &serde_json::Value) -> Option<UserId> {
    let sub = claims.get("sub")?;
    let text = match sub {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => number.as_i64().map(|n| n.to_string()),
        _ => None,
    }?;
    text.trim().parse::<u32>().ok().map(UserId)
}

/// Decodes the middle segment of a JWT (base64url) into a JSON object.
/// Tokens are not verified (client-side OAuth flow); only read.
pub(crate) fn decode_jwt_payload(token: &str) -> Result<serde_json::Value, AuthError> {
    let segments: Vec<&str> = token.split('.').collect();
    if segments.len() != 3 || segments.iter().any(|segment| segment.is_empty()) {
        return Err(AuthError::InvalidToken(
            "not a JWT (expected header.payload.signature)".to_string(),
        ));
    }
    let payload = decode_base64url(segments[1])?;
    let claims: serde_json::Value = serde_json::from_slice(&payload)
        .map_err(|error| AuthError::InvalidToken(format!("JWT payload: {error}")))?;
    Ok(claims)
}

fn decode_base64url(segment: &str) -> Result<Vec<u8>, AuthError> {
    const URL_SAFE: base64::engine::GeneralPurpose =
        base64::engine::general_purpose::URL_SAFE_NO_PAD;
    URL_SAFE
        .decode(segment)
        .or_else(|_| {
            // Some producers pad; retry accepting padding.
            base64::engine::general_purpose::URL_SAFE.decode(segment)
        })
        .map_err(|error| AuthError::InvalidToken(format!("base64url payload: {error}")))
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Cryptographically random bytes for state nonces.
pub(crate) fn random_bytes(buffer: &mut [u8]) -> Result<(), getrandom::Error> {
    getrandom::fill(buffer)
}

fn random_state() -> String {
    let mut bytes = [0u8; 16];
    if random_bytes(&mut bytes).is_err() {
        // Fallback: time-based entropy is weak but keeps the flow usable.
        let seed = now_unix().to_le_bytes();
        bytes[..8].copy_from_slice(&seed);
        bytes[8..].copy_from_slice(&seed);
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
