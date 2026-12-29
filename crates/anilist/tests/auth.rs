//! Auth flow tests: authorize URL shape, paste parsing (token + code), the
//! loopback relay (code via query string, no JS), and the token exchange
//! contract (request shape, expiry precedence, sanitization).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use zeroize::Zeroize;

use anilist::auth::{
    AUTHORIZE_URL, AuthConfig, AuthError, AuthFlow, ClientSecret, PIN_REDIRECT_URI, PastedAuth,
    REDIRECT_URI, RedirectMode, TOKEN_URL,
};
use anilist::token::SecretToken;
use anilist::transport::{HttpRequest, HttpResponse, Transport, TransportError};

/// Builds a syntactically valid JWT with the given payload claims.
fn make_jwt(payload: &serde_json::Value) -> String {
    let encode = |part: &serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(part.to_string())
    };
    let header = serde_json::json!({ "alg": "HS256", "typ": "JWT" });
    let signature =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"not-a-real-signature");
    format!("{}.{}.{}", encode(&header), encode(payload), signature)
}

/// A transport that records the exchange request and answers with a canned
/// response, so the request shape and response parsing are pinned offline.
struct MockTransport {
    response: Result<HttpResponse, TransportError>,
    recorded: Mutex<Vec<HttpRequest>>,
}

impl MockTransport {
    fn answering(body: &serde_json::Value) -> Arc<Self> {
        Arc::new(Self {
            response: Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                body: body.to_string().into_bytes(),
            }),
            recorded: Mutex::new(Vec::new()),
        })
    }

    fn failing(error: TransportError) -> Arc<Self> {
        Arc::new(Self {
            response: Err(error),
            recorded: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.recorded.lock().expect("recorded lock").clone()
    }
}

#[async_trait::async_trait]
impl Transport for MockTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.recorded.lock().expect("recorded lock").push(request);
        self.response.clone()
    }
}

/// A transport for tests that must never reach the network.
struct UnusedTransport;

#[async_trait::async_trait]
impl Transport for UnusedTransport {
    async fn send(&self, _request: HttpRequest) -> Result<HttpResponse, TransportError> {
        panic!("this test must not issue an exchange request");
    }
}

fn paste_flow() -> AuthFlow {
    AuthFlow::new(
        AuthConfig {
            client_id: "12345".to_string(),
            client_secret: ClientSecret::new("top-secret".to_string()),
            redirect: RedirectMode::Fixed(PIN_REDIRECT_URI.to_string()),
            callback_timeout: Duration::from_secs(60),
        },
        Arc::new(UnusedTransport),
    )
}

fn fixed_flow(uri: &str) -> AuthFlow {
    AuthFlow::new(
        AuthConfig {
            client_id: "12345".to_string(),
            client_secret: ClientSecret::new("top-secret".to_string()),
            redirect: RedirectMode::Fixed(uri.to_string()),
            callback_timeout: Duration::from_secs(30),
        },
        Arc::new(UnusedTransport),
    )
}

fn exchange_flow(response: Arc<MockTransport>) -> AuthFlow {
    AuthFlow::new(
        AuthConfig {
            client_id: "12345".to_string(),
            client_secret: ClientSecret::new("top-secret".to_string()),
            redirect: RedirectMode::default(),
            callback_timeout: Duration::from_secs(30),
        },
        response,
    )
}

fn pasted_token(result: Result<PastedAuth, AuthError>) -> anilist::auth::TokenBundle {
    match result {
        Ok(PastedAuth::Token(bundle)) => bundle,
        Ok(other) => panic!("expected a pasted token, got {other:?}"),
        Err(error) => panic!("expected a pasted token, got {error:?}"),
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[test]
fn fragment_with_expires_in_wins() {
    let jwt = make_jwt(&serde_json::json!({ "exp": 2_000_000_000u64, "sub": "42" }));
    let flow = paste_flow();
    let bundle = pasted_token(flow.parse_pasted(&format!(
        "https://anilist.co/callback#access_token={jwt}&expires_in=3600&token_type=Bearer"
    )));

    assert_eq!(bundle.access_token.expose(), jwt);
    assert_eq!(bundle.token_type.as_deref(), Some("Bearer"));
    // expires_in wins over the JWT exp claim.
    let delta = bundle.expires_at.abs_diff(now() + 3600);
    assert!(delta < 5, "expires_at is now + expires_in (delta {delta})");
    assert_eq!(bundle.user_id.map(|id| id.get()), Some(42));
}

#[test]
fn raw_jwt_uses_exp_claim() {
    let exp = 2_500_000_000u64;
    let jwt = make_jwt(&serde_json::json!({ "exp": exp, "sub": "7" }));
    let flow = paste_flow();
    let bundle = pasted_token(flow.parse_pasted(&jwt));

    assert_eq!(bundle.expires_at, exp);
    assert_eq!(bundle.user_id.map(|id| id.get()), Some(7));
    assert_eq!(bundle.token_type.as_deref(), Some("Bearer"));
}

#[test]
fn fragment_without_expires_in_falls_back_to_jwt() {
    let exp = 2_400_000_000u64;
    let jwt = make_jwt(&serde_json::json!({ "exp": exp }));
    let flow = paste_flow();
    let bundle = pasted_token(flow.parse_pasted(&format!("access_token={jwt}")));

    assert_eq!(bundle.expires_at, exp);
    assert_eq!(bundle.user_id, None, "no sub claim → no user id");
}

#[test]
fn missing_expiration_is_invalid() {
    let jwt = make_jwt(&serde_json::json!({ "sub": "1" }));
    let flow = paste_flow();
    let error = flow
        .parse_pasted(&format!("access_token={jwt}"))
        .expect_err("no exp and no expires_in");
    assert!(matches!(error, AuthError::InvalidToken(_)), "got {error:?}");

    let error = flow.parse_pasted("").expect_err("empty input");
    assert!(matches!(error, AuthError::MissingToken));
}

#[test]
fn state_mismatch_is_rejected() {
    let jwt = make_jwt(&serde_json::json!({ "exp": 2_000_000_000u64 }));
    let flow = paste_flow();
    let begin = flow.begin().expect("pin flow begins");
    assert!(begin.relay.is_none(), "pin mode has no relay");

    // Wrong state.
    let error = flow
        .parse_pasted(&format!("access_token={jwt}&state=wrongstate"))
        .expect_err("state mismatch");
    assert!(matches!(error, AuthError::StateMismatch), "got {error:?}");

    // Correct state passes.
    let bundle =
        pasted_token(flow.parse_pasted(&format!("access_token={jwt}&state={}", begin.state)));
    assert_eq!(bundle.access_token.expose(), jwt);

    // Missing state in the input is tolerated (AniList may not echo it).
    flow.begin().expect("second begin refreshes state");
    pasted_token(flow.parse_pasted(&format!("access_token={jwt}")));
}

#[test]
fn pasted_code_becomes_authorization_code() {
    let flow = AuthFlow::new(
        AuthConfig {
            client_id: "12345".to_string(),
            client_secret: ClientSecret::new("top-secret".to_string()),
            redirect: RedirectMode::default(),
            callback_timeout: Duration::from_secs(30),
        },
        Arc::new(UnusedTransport),
    );
    let begin = flow.begin().expect("fixed loopback flow begins");
    let pasted = flow
        .parse_pasted(&format!(
            "http://localhost:2013/callback?code=pasted-code-9&state={}",
            begin.state
        ))
        .expect("code redirect parses");
    match pasted {
        PastedAuth::Code(authorization) => {
            assert_eq!(authorization.code.expose(), "pasted-code-9");
            assert_eq!(
                authorization.redirect_uri, REDIRECT_URI,
                "the code is exchanged for the flow's fixed redirect"
            );
        }
        PastedAuth::Token(_) => panic!("a code redirect must not become a token"),
    }

    // A wrong echoed state is rejected on the code path too.
    let error = flow
        .parse_pasted("code=pasted-code-9&state=wrongstate")
        .expect_err("state mismatch on the code path");
    assert!(matches!(error, AuthError::StateMismatch), "got {error:?}");
}

#[test]
fn authorize_url_shape() {
    // Default redirect is the fixed registered URI.
    assert_eq!(
        RedirectMode::default(),
        RedirectMode::Fixed(REDIRECT_URI.to_string())
    );
    assert_eq!(REDIRECT_URI, "http://localhost:2013/callback");
    assert_eq!(TOKEN_URL, "https://anilist.co/api/v2/oauth/token");

    let flow = fixed_flow(REDIRECT_URI);
    let begin = flow.begin().expect("loopback flow begins");
    let url = url::Url::parse(&begin.url).expect("authorize URL parses");
    assert_eq!(
        url.as_str().strip_suffix('?').unwrap_or(url.as_str()),
        begin.url
    );
    assert_eq!(url.host_str(), Some("anilist.co"));
    assert_eq!(url.path(), "/api/v2/oauth/authorize");
    assert_eq!(AUTHORIZE_URL, "https://anilist.co/api/v2/oauth/authorize");

    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert!(pairs.contains(&("client_id".to_string(), "12345".to_string())));
    assert!(
        pairs.contains(&("redirect_uri".to_string(), REDIRECT_URI.to_string())),
        "the authorization code grant sends the registered redirect URI"
    );
    assert!(pairs.contains(&("response_type".to_string(), "code".to_string())));
    assert!(
        pairs.iter().any(|(key, _)| key == "state"),
        "state parameter is sent"
    );
    assert_eq!(pairs.iter().filter(|(k, _)| k == "state").count(), 1);
    let state_value = pairs.iter().find(|(k, _)| k == "state").unwrap().1.clone();
    assert_eq!(state_value, begin.state);
    assert_eq!(state_value.len(), 32, "16 random bytes hex-encoded");
    assert!(begin.relay.is_some(), "loopback redirect binds a relay");
    assert_eq!(
        begin.relay.as_ref().unwrap().local_addr().port(),
        2013,
        "fixed registered port, never an ephemeral one"
    );
}

#[test]
fn missing_client_id_fails_cleanly() {
    let flow = AuthFlow::new(
        AuthConfig {
            client_id: String::new(),
            client_secret: ClientSecret::new("top-secret".to_string()),
            redirect: RedirectMode::default(),
            callback_timeout: Duration::from_secs(30),
        },
        Arc::new(UnusedTransport),
    );
    assert!(!flow.configured(), "no client id → not configured");
    match flow.begin() {
        Err(AuthError::MissingClientId) => {}
        Err(other) => panic!("expected MissingClientId, got {other:?}"),
        Ok(_) => panic!("empty client id must fail"),
    }
}

#[test]
fn missing_client_secret_fails_cleanly() {
    let flow = AuthFlow::new(
        AuthConfig {
            client_id: "12345".to_string(),
            client_secret: ClientSecret::new(String::new()),
            redirect: RedirectMode::default(),
            callback_timeout: Duration::from_secs(30),
        },
        Arc::new(UnusedTransport),
    );
    assert!(
        !flow.configured(),
        "id set but secret missing → still not configured"
    );
    // Fails before any bind: the port is never opened.
    match flow.begin() {
        Err(AuthError::MissingClientSecret) => {}
        Err(other) => panic!("expected MissingClientSecret, got {other:?}"),
        Ok(_) => panic!("empty client secret must fail"),
    }
}

/// The config never prints the secret, configured or not.
#[test]
fn config_debug_is_redacted() {
    let configured = AuthConfig {
        client_id: "12345".to_string(),
        client_secret: ClientSecret::new("top-secret".to_string()),
        redirect: RedirectMode::default(),
        callback_timeout: Duration::from_secs(30),
    };
    let debug = format!("{configured:?}");
    assert!(!debug.contains("top-secret"), "{debug}");
    assert!(debug.contains("[configured]"), "{debug}");

    let unset = AuthConfig {
        client_id: "12345".to_string(),
        client_secret: ClientSecret::new(String::new()),
        redirect: RedirectMode::default(),
        callback_timeout: Duration::from_secs(30),
    };
    assert!(!format!("{unset:?}").contains("[configured]"));
}

#[tokio::test]
async fn pin_mode_wait_requires_manual_paste() {
    let flow = paste_flow();
    let begin = flow.begin().expect("begin");
    let error = begin.wait().await.expect_err("no relay in pin mode");
    assert!(
        matches!(error, AuthError::ManualPasteRequired),
        "got {error:?}"
    );
}

/// A fixed non-2013 loopback port, so the socket tests never fight each
/// other (or `authorize_url_shape`, which owns 2013) when tests run in
/// parallel. Same code path, same callback route.
const RELAY_URI: &str = "http://localhost:20131/callback";
const MISMATCH_URI: &str = "http://127.0.0.1:20132/callback";

#[tokio::test]
async fn relay_completes_with_code_in_query() {
    let flow = fixed_flow(RELAY_URI);
    let begin = flow.begin().expect("loopback flow begins");
    assert_eq!(begin.redirect_uri, RELAY_URI);
    let addr = begin.relay.as_ref().unwrap().local_addr();
    let state = begin.state.clone();

    let waiter = tokio::spawn(async move { begin.wait().await });
    // Give the accept loop a beat.
    tokio::time::sleep(Duration::from_millis(50)).await;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // 1. POST /token is gone: an implicit-era client gets a 404 and the
    //    relay keeps listening.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"POST /token HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(response.contains("HTTP/1.1 404"), "got {response}");
    stream.shutdown().await.unwrap();

    // 2. Unknown paths 404 too.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET /nope HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(response.contains("HTTP/1.1 404"), "got {response}");
    stream.shutdown().await.unwrap();

    // 3. The code arrives in the QUERY STRING; the page is static, no JS.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!(
                "GET /callback?code=test-code-123&state={state} HTTP/1.1\r\nHost: localhost\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(response.contains("HTTP/1.1 200"), "got {response}");
    assert!(
        response.contains("You can close this tab"),
        "got {response}"
    );
    assert!(
        response.contains("Cache-Control: no-store"),
        "got {response}"
    );
    assert!(
        !response.contains("<script"),
        "the callback page must not carry JS: {response}"
    );
    assert!(
        !response.contains("test-code-123"),
        "the code is never echoed back to the page: {response}"
    );
    stream.shutdown().await.unwrap();

    let authorization = tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .expect("relay completes")
        .expect("wait task joins")
        .expect("authorization code");
    assert_eq!(authorization.code.expose(), "test-code-123");
    assert_eq!(authorization.redirect_uri, RELAY_URI);
}

#[tokio::test]
async fn relay_rejects_state_mismatch() {
    let flow = fixed_flow(MISMATCH_URI);
    let begin = flow.begin().expect("loopback flow begins");
    let addr = begin.relay.as_ref().unwrap().local_addr();

    let waiter = tokio::spawn(async move { begin.wait().await });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    stream
        .write_all(
            b"GET /callback?code=test-code-123&state=malicious HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(response.contains("HTTP/1.1 400"), "got {response}");
    assert!(response.contains("Sign-in failed"), "error page served");
    assert!(
        !response.contains("<script"),
        "the error page must not carry JS: {response}"
    );
    stream.shutdown().await.unwrap();

    let error = tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .expect("relay completes")
        .expect("wait task joins")
        .expect_err("state mismatch");
    assert!(matches!(error, AuthError::StateMismatch));
}

/// The exchange request carries exactly the five documented parameters as a
/// JSON body, to `TOKEN_URL`, through the injected transport (never the
/// GraphQL pipeline).
#[tokio::test]
async fn exchange_request_shape() {
    let jwt = make_jwt(&serde_json::json!({
        "exp": 4_102_444_800u64, // year 2100; must lose to expires_in
        "sub": "42",
    }));
    let mock = MockTransport::answering(&serde_json::json!({
        "access_token": jwt,
        "token_type": "Bearer",
        "expires_in": 31536000u64,
    }));
    let flow = exchange_flow(mock.clone());
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("test-code-123".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };

    let bundle = flow
        .exchange(&authorization)
        .await
        .expect("exchange succeeds");

    let requests = mock.requests();
    assert_eq!(requests.len(), 1, "exactly one request, no retries");
    let request = &requests[0];
    assert_eq!(request.url, TOKEN_URL);
    let header = |name: &str| {
        request
            .headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(header("Content-Type"), Some("application/json"));
    assert_eq!(header("Accept"), Some("application/json"));
    assert!(
        header("Authorization").is_none(),
        "the exchange must not carry an Authorization header"
    );
    let body: serde_json::Value = serde_json::from_slice(&request.body).expect("body is JSON");
    let object = body.as_object().expect("body is a JSON object");
    assert_eq!(object.len(), 5, "exactly the five parameters: {object:?}");
    assert_eq!(
        object.get("grant_type").and_then(serde_json::Value::as_str),
        Some("authorization_code")
    );
    assert_eq!(
        object.get("client_id").and_then(serde_json::Value::as_str),
        Some("12345")
    );
    assert_eq!(
        object
            .get("client_secret")
            .and_then(serde_json::Value::as_str),
        Some("top-secret")
    );
    assert_eq!(
        object
            .get("redirect_uri")
            .and_then(serde_json::Value::as_str),
        Some(REDIRECT_URI),
        "redirect_uri is byte-equal to the registered URI"
    );
    assert_eq!(
        object.get("code").and_then(serde_json::Value::as_str),
        Some("test-code-123")
    );

    // expires_in wins over the JWT's far-future exp.
    let delta = bundle.expires_at.abs_diff(now() + 31536000);
    assert!(delta < 5, "expires_at is now + expires_in (delta {delta})");
    assert_eq!(bundle.token_type.as_deref(), Some("Bearer"));
    assert_eq!(bundle.user_id.map(|id| id.get()), Some(42));
    // The bundle never prints the token.
    assert!(!format!("{bundle:?}").contains("eyJ"), "bundle is redacted");
}

#[tokio::test]
async fn exchange_expires_absolute_wins() {
    let jwt = make_jwt(&serde_json::json!({ "exp": 4_102_444_800u64 }));
    let mock = MockTransport::answering(&serde_json::json!({
        "access_token": jwt,
        "expires_in": 31536000u64,
        "expires": 9_999_999_999u64,
    }));
    let flow = exchange_flow(mock);
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("c".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };
    let bundle = flow.exchange(&authorization).await.expect("exchange");
    assert_eq!(
        bundle.expires_at, 9_999_999_999,
        "absolute expires wins over expires_in and the JWT"
    );
}

#[tokio::test]
async fn exchange_falls_back_to_jwt_exp() {
    let exp = 2_500_000_000u64;
    let jwt = make_jwt(&serde_json::json!({ "exp": exp, "sub": "7" }));
    let mock = MockTransport::answering(&serde_json::json!({ "access_token": jwt }));
    let flow = exchange_flow(mock);
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("c".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };
    let bundle = flow.exchange(&authorization).await.expect("exchange");
    assert_eq!(bundle.expires_at, exp, "JWT exp is the last fallback");
    assert_eq!(
        bundle.token_type.as_deref(),
        Some("Bearer"),
        "token_type defaults to Bearer"
    );
    assert_eq!(bundle.user_id.map(|id| id.get()), Some(7));
}

#[tokio::test]
async fn exchange_tolerates_unknown_fields_and_drops_refresh() {
    let jwt = make_jwt(&serde_json::json!({ "exp": 2_500_000_000u64 }));
    let mock = MockTransport::answering(&serde_json::json!({
        "access_token": jwt,
        "scope": "all",
        "refresh_token": "refresh-token-value",
        "unknown_field": { "nested": true },
    }));
    let flow = exchange_flow(mock);
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("c".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };
    let bundle = flow.exchange(&authorization).await.expect("exchange");
    // Unknown fields tolerated; the refresh token value is dropped, never
    // stored or printed.
    assert!(
        !format!("{bundle:?}").contains("refresh-token-value"),
        "the refresh token must be discarded"
    );
    assert!(
        !format!("{bundle:?}").contains("\"nested\":true"),
        "unknown fields are not carried into the bundle"
    );
}

#[tokio::test]
async fn exchange_missing_expiration_is_invalid() {
    let jwt = make_jwt(&serde_json::json!({ "sub": "1" }));
    let mock = MockTransport::answering(&serde_json::json!({ "access_token": jwt }));
    let flow = exchange_flow(mock);
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("c".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };
    let error = flow.exchange(&authorization).await.expect_err("no expiry");
    assert!(
        matches!(&error, AuthError::InvalidToken(message) if message.contains("missing expiration")),
        "got {error:?}"
    );
}

/// A rejected exchange is sanitized: the documented error fields survive,
/// the raw body, the client secret and the code never do.
#[tokio::test]
async fn exchange_rejection_is_sanitized() {
    let mock = Arc::new(MockTransport {
        response: Ok(HttpResponse {
            status: 400,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: serde_json::json!({
                "error": "invalid_grant",
                "error_description": "The authorization code is invalid",
                "raw_debug": "top-secret test-code-123",
            })
            .to_string()
            .into_bytes(),
        }),
        recorded: Mutex::new(Vec::new()),
    });
    let flow = exchange_flow(mock);
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("test-code-123".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };

    let error = flow.exchange(&authorization).await.expect_err("rejected");
    match &error {
        AuthError::ExchangeFailed { status, detail } => {
            assert_eq!(*status, 400);
            assert!(detail.contains("invalid_grant"), "{detail}");
            assert!(
                detail.contains("The authorization code is invalid"),
                "{detail}"
            );
        }
        other => panic!("expected ExchangeFailed, got {other:?}"),
    }
    let rendered = format!("{error} {error:?}");
    assert!(
        !rendered.contains("top-secret"),
        "the secret must never surface: {rendered}"
    );
    assert!(
        !rendered.contains("test-code-123"),
        "the code must never surface: {rendered}"
    );
    assert!(
        !rendered.contains("raw_debug"),
        "the raw body must never surface: {rendered}"
    );
}

/// Non-JSON and non-UTF-8 rejection bodies become a byte count; a 200 body
/// that is not the documented token object is named, not dumped.
#[tokio::test]
async fn exchange_unparseable_bodies_are_sanitized() {
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("c".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };

    let non_json = Arc::new(MockTransport {
        response: Ok(HttpResponse {
            status: 400,
            headers: vec![],
            body: b"<html>top-secret</html>".to_vec(),
        }),
        recorded: Mutex::new(Vec::new()),
    });
    let error = exchange_flow(non_json)
        .exchange(&authorization)
        .await
        .expect_err("non-JSON body");
    match &error {
        AuthError::ExchangeFailed { status, detail } => {
            assert_eq!(*status, 400);
            assert_eq!(detail, "non-JSON body (23 bytes)");
        }
        other => panic!("expected ExchangeFailed, got {other:?}"),
    }
    assert!(
        !format!("{error}").contains("top-secret"),
        "the raw body must never surface"
    );

    let bad_json = Arc::new(MockTransport {
        response: Ok(HttpResponse {
            status: 200,
            headers: vec![],
            body: b"{\"unexpected\": top-secret test-code-123}".to_vec(),
        }),
        recorded: Mutex::new(Vec::new()),
    });
    let error = exchange_flow(bad_json)
        .exchange(&authorization)
        .await
        .expect_err("200 with bad JSON");
    match &error {
        AuthError::ExchangeFailed { status, detail } => {
            assert_eq!(*status, 200);
            assert_eq!(detail, "response was not the documented token object");
        }
        other => panic!("expected ExchangeFailed, got {other:?}"),
    }
    assert!(
        !format!("{error}").contains("top-secret"),
        "the raw body must never surface"
    );
}

/// Transport-level failures surface as `ExchangeTransport` with no request
/// data attached.
#[tokio::test]
async fn exchange_transport_failure_is_reported() {
    let mock = MockTransport::failing(TransportError::Connect("refused".to_string()));
    let flow = exchange_flow(mock);
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("c".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };
    let error = flow
        .exchange(&authorization)
        .await
        .expect_err("connect fails");
    assert!(
        matches!(&error, AuthError::ExchangeTransport(detail) if detail.contains("refused")),
        "got {error:?}"
    );
}

/// Blank credentials fail the exchange before any request is sent.
#[tokio::test]
async fn exchange_requires_credentials() {
    let authorization = anilist::auth::AuthorizationCode {
        code: ClientSecret::new("c".to_string()),
        redirect_uri: REDIRECT_URI.to_string(),
    };
    for secret in ["", "   "] {
        let flow = AuthFlow::new(
            AuthConfig {
                client_id: "12345".to_string(),
                client_secret: ClientSecret::new(secret.to_string()),
                redirect: RedirectMode::default(),
                callback_timeout: Duration::from_secs(30),
            },
            Arc::new(UnusedTransport),
        );
        let error = flow.exchange(&authorization).await.expect_err("no secret");
        assert!(
            matches!(error, AuthError::MissingClientSecret),
            "got {error:?}"
        );
    }
}

/// SecretToken never leaks through Debug/Display and zeroizes on drop.
#[test]
fn secret_token_redacted_and_zeroized() {
    let token = SecretToken::new("super-secret".to_string());
    assert_eq!(format!("{token:?}"), "[redacted]");
    assert_eq!(format!("{token}"), "[redacted]");
    let mut token = token;
    token.zeroize();
    // After zeroize the inner string is emptied (best-effort assert).
    assert_eq!(token.expose(), "");
}

/// ClientSecret never leaks through Debug/Display and zeroizes on drop.
#[test]
fn client_secret_redacted_and_zeroized() {
    let secret = ClientSecret::new("super-secret".to_string());
    assert_eq!(format!("{secret:?}"), "[redacted]");
    assert_eq!(format!("{secret}"), "[redacted]");
    let mut secret = secret;
    secret.zeroize();
    assert_eq!(secret.expose(), "");
}
