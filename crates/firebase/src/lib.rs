//! Phase 0 Spike 1 — Firebase Auth + Firestore over plain REST, from Rust/WASM.
//!
//! # Status
//! Implemented (2026-12-26). Builds for native + wasm32, trunk build verified,
//! mock-mode flow verified in headless Chromium. Real-network proof still
//! needs Adam's test Firebase project config (see `FIREBASE_SETUP.md`).
//!
//! # Why REST, not an SDK
//! There is **no official Firebase SDK for Rust**. This spike uses raw REST +
//! gloo-net (browser fetch) so we own the token lifecycle and the Firestore
//! wire format, with no dependency on an unmaintained third-party crate.
//!
//! # Endpoints (verified against Firebase docs, Dec 2026)
//! Auth (Identity Toolkit REST):
//!   POST https://identitytoolkit.googleapis.com/v1/accounts:signInWithPassword?key=API_KEY
//!   POST https://securetoken.googleapis.com/v1/token?key=API_KEY   (refresh; form-urlencoded)
//! Firestore (v1 REST):
//!   GET  https://firestore.googleapis.com/v1/projects/{p}/databases/(default)/documents/{path}
//!   POST .../documents/{collection}?documentId=X (create, chosen ID)
//!   PATCH .../documents/{path}                   (update / upsert)
//!   POST .../documents:runQuery                  (structured query)
//!   POST .../documents:commit                    (atomic batch)
//!   POST .../documents:batchGet                  (read many docs at once)
//! All Firestore calls carry: `Authorization: Bearer <idToken>`.
//!
//! # Layout
//! - This file: config, wire types, Auth/Firestore clients (real REST over
//!   gloo-net on wasm32; stubbed on native so `cargo check`/`cargo test`
//!   cover the pure logic), `Backend` (real-or-mock switch with
//!   401-refresh-once-and-retry), the in-memory `mock` backend, `Poller`.
//! - `app.rs`: the Leptos CSR UI (wasm-only) + `#[wasm_bindgen(start)]`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

// ===========================================================================
// Time — no chrono: the WASM clock is js_sys::Date, the native clock is
// SystemTime; RFC 3339 formatting is a small civil-date computation.
// ===========================================================================

/// Unix time in milliseconds.
pub fn now_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// Current time as RFC 3339 UTC, e.g. `2026-12-26T15:10:00.123Z`.
/// Firestore `timestampValue` accepts this shape.
pub fn now_iso() -> String {
    let ms = now_ms();
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y,
        m,
        d,
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60,
        millis
    )
}

/// Howard Hinnant's civil-from-days algorithm (public domain).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ===========================================================================
// Config
// ===========================================================================

/// Web config of the NEW (isolated, test-only) Firebase project.
/// Values come from `firebase-config.json` (see FIREBASE_SETUP.md) — never
/// from the production project. `api_key` is the Firebase *Web API key*: it
/// identifies the project to Google and ships in client apps by design, but
/// it must still never be the production project's key in this tree.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FirebaseConfig {
    pub api_key: String,
    pub auth_domain: String,
    pub project_id: String,
    pub storage_bucket: String,
    pub messaging_sender_id: String,
    pub app_id: String,
}

impl FirebaseConfig {
    pub fn auth_base(&self) -> String {
        format!(
            "https://identitytoolkit.googleapis.com/v1/accounts:signInWithPassword?key={}",
            self.api_key
        )
    }
    pub fn token_base(&self) -> String {
        format!(
            "https://securetoken.googleapis.com/v1/token?key={}",
            self.api_key
        )
    }
    pub fn firestore_base(&self) -> String {
        format!(
            "https://firestore.googleapis.com/v1/projects/{}/databases/(default)/documents",
            self.project_id
        )
    }
}

// ===========================================================================
// HTTP layer — browser fetch via gloo-net on wasm32; stub on native so the
// pure logic (error mapping, wire format, mock backend) is testable on host.
// ===========================================================================

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// Bug 3 fix: every browser fetch is bounded. A hung fetch (flaky egress,
/// stalled proxy) used to hang forever with no timeout, and the caller held
/// the Backend mutex across that await, so the app could not even reach the
/// login form again. Now the whole send+read races a 15 s timer and returns
/// a plain timeout error, which callers turn into a clean login fallback.
pub const HTTP_TIMEOUT_MS: u32 = 15_000;

#[cfg(target_arch = "wasm32")]
async fn http_request(
    method: &str,
    url: &str,
    content_type: Option<&str>,
    body: Option<&str>,
    bearer: Option<&str>,
) -> Result<HttpResponse, String> {
    use futures::future::{select, Either};
    use gloo_timers::future::TimeoutFuture;
    let fut = do_http_request(method, url, content_type, body, bearer);
    match select(
        Box::pin(fut),
        Box::pin(TimeoutFuture::new(HTTP_TIMEOUT_MS)),
    )
    .await
    {
        Either::Left((result, _)) => result,
        Either::Right((_, _)) => Err(format!(
            "request timed out after {HTTP_TIMEOUT_MS}ms"
        )),
    }
}

/// The actual fetch (send + read body), without the timeout race.
/// Split out so `http_request` can race the whole thing against a timer;
/// `select` drops the losing future, so a timed-out fetch cannot stall
/// the caller even if the underlying promise never settles.
#[cfg(target_arch = "wasm32")]
async fn do_http_request(
    method: &str,
    url: &str,
    content_type: Option<&str>,
    body: Option<&str>,
    bearer: Option<&str>,
) -> Result<HttpResponse, String> {
    use gloo_net::http::Request;
    let mut req = match method {
        "GET" => Request::get(url),
        "POST" => Request::post(url),
        "PATCH" => Request::patch(url),
        _ => return Err(format!("unsupported method {method}")),
    };
    if let Some(ct) = content_type {
        req = req.header("Content-Type", ct);
    }
    if let Some(tok) = bearer {
        req = req.header("Authorization", &format!("Bearer {tok}"));
    }
    let req = match body {
        // gloo-net 0.6: body()/build() return Result<Request, Error>.
        Some(b) => req.body(b.to_string()).map_err(|e| e.to_string())?,
        None => req.build().map_err(|e| e.to_string())?,
    };
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status();
    let body = resp.text().await.map_err(|e| e.to_string())?;
    Ok(HttpResponse { status, body })
}

#[cfg(not(target_arch = "wasm32"))]
async fn http_request(
    _method: &str,
    _url: &str,
    _content_type: Option<&str>,
    _body: Option<&str>,
    _bearer: Option<&str>,
) -> Result<HttpResponse, String> {
    Err("HTTP is wasm-only (browser fetch); use the mock backend on native".into())
}

/// Minimal percent-encoding for the form-urlencoded refresh body
/// (avoids a `urlencoding` dependency for one call).
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ===========================================================================
// Auth — Identity Toolkit REST
// ===========================================================================

/// Response of `accounts:signInWithPassword`.
/// Field names are camelCase here; the refresh endpoint uses snake_case
/// (`id_token`, `expires_in`) — do not mix them up.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInResponse {
    #[serde(rename = "idToken")]
    pub id_token: String,
    #[serde(rename = "refreshToken")]
    pub refresh_token: String,
    /// Seconds as a string, always "3600" in practice (ID tokens live 1h,
    /// fixed, not configurable).
    pub expires_in: String,
    #[serde(rename = "localId")]
    pub local_id: String, // the user's UID — key user data by this, not email
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub registered: Option<bool>,
}

/// Response of `securetoken.googleapis.com/v1/token` (refresh).
/// NOTE: snake_case, and Content-Type is `application/x-www-form-urlencoded`,
/// not JSON — `grant_type=refresh_token&refresh_token=...`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshResponse {
    pub id_token: String,
    /// May rotate on refresh — ALWAYS persist the newest value.
    pub refresh_token: String,
    pub expires_in: String, // "3600"
    pub token_type: String,  // "Bearer"
    pub user_id: String,
    pub project_id: String,
}

/// Auth error body: HTTP 400 with `{"error": {"code": 400, "message": "..."}}`.
/// `message` is often prefixed, e.g. `INVALID_LOGIN_CREDENTIALS`,
/// `EMAIL_NOT_FOUND`, `INVALID_PASSWORD`, `TOO_MANY_ATTEMPTS_TRY_LATER`,
/// `USER_DISABLED`, `INVALID_REFRESH_TOKEN` (refresh only).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirebaseErrorBody {
    pub error: FirebaseErrorDetail,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirebaseErrorDetail {
    pub code: u16,
    pub message: String,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum AuthError {
    #[error("invalid email or password")]
    BadCredentials,
    #[error("too many attempts — try again later")]
    TooManyAttempts,
    #[error("account disabled")]
    Disabled,
    #[error("session expired — sign in again")]
    SessionExpired, // refresh token rejected (INVALID_REFRESH_TOKEN / TOKEN_EXPIRED)
    #[error("network error: {0}")]
    Network(String),
    #[error("firebase error {code}: {message}")]
    Firebase { code: u16, message: String },
}

/// Map a parsed Firebase error body onto the typed `AuthError`.
/// The `message` may carry a suffix after a colon — only the first token
/// is the error code.
pub fn map_auth_error(body: &FirebaseErrorBody) -> AuthError {
    let msg = body.error.message.as_str();
    let first = msg.split(':').next().unwrap_or(msg).trim();
    match first {
        "INVALID_LOGIN_CREDENTIALS" | "EMAIL_NOT_FOUND" | "INVALID_PASSWORD"
        | "INVALID_EMAIL" => AuthError::BadCredentials,
        "TOO_MANY_ATTEMPTS_TRY_LATER" => AuthError::TooManyAttempts,
        "USER_DISABLED" => AuthError::Disabled,
        "INVALID_REFRESH_TOKEN" | "TOKEN_EXPIRED" => AuthError::SessionExpired,
        _ => AuthError::Firebase {
            code: body.error.code,
            message: msg.to_string(),
        },
    }
}

/// Turn a non-200 HTTP response into an `AuthError`, parsing the Firebase
/// error body when possible.
fn auth_error_from_http(resp: &HttpResponse) -> AuthError {
    match serde_json::from_str::<FirebaseErrorBody>(&resp.body) {
        Ok(body) => map_auth_error(&body),
        Err(_) => AuthError::Firebase {
            code: resp.status,
            message: resp.body.chars().take(300).collect(),
        },
    }
}

/// `{"email","password","returnSecureToken":true}` — pure, unit-tested.
pub fn sign_in_body(email: &str, password: &str) -> String {
    serde_json::json!({
        "email": email,
        "password": password,
        "returnSecureToken": true,
    })
    .to_string()
}

/// `grant_type=refresh_token&refresh_token=...` (form-urlencoded) — pure.
pub fn refresh_body(refresh_token: &str) -> String {
    format!(
        "grant_type=refresh_token&refresh_token={}",
        percent_encode(refresh_token)
    )
}

/// In-memory + persisted session. ID token lives ~1h; refresh token is
/// long-lived until revoked / password change / explicit sign-out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub uid: String,
    pub email: String,
    pub id_token: String,
    pub refresh_token: String,
    /// Unix millis when the ID token expires (now + expires_in*1000).
    pub expires_at_ms: i64,
}

impl Session {
    pub fn from_sign_in(resp: SignInResponse, email: String, now_ms: i64) -> Self {
        let ttl: i64 = resp.expires_in.parse().unwrap_or(3600);
        Self {
            uid: resp.local_id,
            email,
            id_token: resp.id_token,
            refresh_token: resp.refresh_token,
            expires_at_ms: now_ms + ttl * 1000,
        }
    }
    pub fn from_refresh(resp: RefreshResponse, email: String, now_ms: i64) -> Self {
        let ttl: i64 = resp.expires_in.parse().unwrap_or(3600);
        Self {
            uid: resp.user_id,
            email,
            id_token: resp.id_token,
            refresh_token: resp.refresh_token,
            expires_at_ms: now_ms + ttl * 1000,
        }
    }
    /// Refresh when < 60s of life remain (same 60s buffer the JS SDK uses).
    pub fn needs_refresh(&self, now_ms: i64) -> bool {
        now_ms + 60_000 >= self.expires_at_ms
    }
}

/// Sign-in over HTTP with no session state touched (pure network call).
/// Bug 3 fix: `Backend` calls this *outside* any mutex, then stores the
/// returned session under a brief lock. The old path ran the fetch while
/// holding the caller's Backend mutex, so a hung fetch blocked everything.
pub async fn sign_in_http(
    config: &FirebaseConfig,
    email: &str,
    password: &str,
) -> Result<Session, AuthError> {
    let body = sign_in_body(email, password);
    let resp = http_request(
        "POST",
        &config.auth_base(),
        Some("application/json"),
        Some(&body),
        None,
    )
    .await
    .map_err(AuthError::Network)?;
    if resp.status == 200 {
        let parsed: SignInResponse =
            serde_json::from_str(&resp.body).map_err(|e| AuthError::Network(e.to_string()))?;
        let session = Session::from_sign_in(parsed, email.to_string(), now_ms());
        token_store::persist(&session);
        Ok(session)
    } else {
        Err(auth_error_from_http(&resp))
    }
}

/// Refresh over HTTP with no session state touched (pure network call).
/// On failure the stored token is cleared, as before.
pub async fn refresh_http(
    config: &FirebaseConfig,
    refresh_token: &str,
    email: &str,
) -> Result<Session, AuthError> {
    let body = refresh_body(refresh_token);
    let resp = http_request(
        "POST",
        &config.token_base(),
        Some("application/x-www-form-urlencoded"),
        Some(&body),
        None,
    )
    .await
    .map_err(AuthError::Network)?;
    if resp.status == 200 {
        let parsed: RefreshResponse =
            serde_json::from_str(&resp.body).map_err(|e| AuthError::Network(e.to_string()))?;
        let session = Session::from_refresh(parsed, email.to_string(), now_ms());
        token_store::persist(&session);
        Ok(session)
    } else {
        token_store::clear();
        Err(auth_error_from_http(&resp))
    }
}

/// Auth client (real REST). The same flow runs against the in-memory mock
/// when no Firebase config is present — see `Backend` / `mock`.
pub struct AuthClient {
    pub config: FirebaseConfig,
    pub session: Option<Session>,
}

impl AuthClient {
    pub fn new(config: FirebaseConfig) -> Self {
        Self {
            config,
            session: None,
        }
    }

    /// POST accounts:signInWithPassword. 200 -> Session; 400 -> typed error.
    pub async fn sign_in(&mut self, email: &str, password: &str) -> Result<Session, AuthError> {
        let body = sign_in_body(email, password);
        let resp = http_request(
            "POST",
            &self.config.auth_base(),
            Some("application/json"),
            Some(&body),
            None,
        )
        .await
        .map_err(AuthError::Network)?;
        if resp.status == 200 {
            let parsed: SignInResponse =
                serde_json::from_str(&resp.body).map_err(|e| AuthError::Network(e.to_string()))?;
            let session = Session::from_sign_in(parsed, email.to_string(), now_ms());
            token_store::persist(&session);
            self.session = Some(session.clone());
            Ok(session)
        } else {
            Err(auth_error_from_http(&resp))
        }
    }

    /// POST securetoken.googleapis.com/v1/token with the stored refresh token.
    /// Failure (INVALID_REFRESH_TOKEN) -> SessionExpired: storage cleared,
    /// caller must force sign-in.
    pub async fn refresh(&mut self) -> Result<Session, AuthError> {
        let old = self
            .session
            .as_ref()
            .ok_or(AuthError::SessionExpired)?
            .clone();
        self.refresh_with_token(&old.refresh_token, &old.email, &old.uid)
            .await
    }

    /// Refresh from an explicit token (used on boot restore from localStorage).
    /// `uid` is accepted for signature symmetry with `restore()`; the
    /// refresh response itself carries the authoritative user_id.
    pub async fn refresh_with_token(
        &mut self,
        refresh_token: &str,
        email: &str,
        _uid: &str,
    ) -> Result<Session, AuthError> {
        let body = refresh_body(refresh_token);
        let resp = http_request(
            "POST",
            &self.config.token_base(),
            Some("application/x-www-form-urlencoded"),
            Some(&body),
            None,
        )
        .await
        .map_err(AuthError::Network)?;
        if resp.status == 200 {
            let parsed: RefreshResponse =
                serde_json::from_str(&resp.body).map_err(|e| AuthError::Network(e.to_string()))?;
            let session = Session::from_refresh(parsed, email.to_string(), now_ms());
            token_store::persist(&session);
            self.session = Some(session.clone());
            Ok(session)
        } else {
            token_store::clear();
            self.session = None;
            Err(auth_error_from_http(&resp))
        }
    }

    /// Try to restore a session from the persisted refresh token (boot).
    /// Returns `None` when nothing is stored (caller shows the login form).
    pub async fn restore(&mut self) -> Result<Session, AuthError> {
        let (token, uid, email) =
            token_store::load().ok_or(AuthError::SessionExpired)?;
        // Sanity: the stored uid must match the token's owner; refresh
        // returns the real uid and we overwrite, so a stale uid is harmless.
        let _ = uid;
        self.refresh_with_token(&token, &email, &uid).await
    }

    /// Returns a usable ID token, refreshing first if <60s remain.
    pub async fn id_token(&mut self) -> Result<String, AuthError> {
        let now = now_ms();
        match &self.session {
            Some(s) if !s.needs_refresh(now) => Ok(s.id_token.clone()),
            Some(_) => Ok(self.refresh().await?.id_token.clone()),
            None => Err(AuthError::SessionExpired),
        }
    }

    pub fn sign_out(&mut self) {
        self.session = None;
        token_store::clear();
    }
}

// ===========================================================================
// Token storage — where the tokens live in the browser
// ===========================================================================
//
// DECISION (spike): persist ONLY the refresh token in localStorage, keep the
// ID token in memory only. Rationale:
//   - The JS SDK persists both in IndexedDB; localStorage is the simpler
//     WASM-accessible equivalent (gloo-storage), readable by any script on
//     the page — same exposure class as the JS SDK's IndexedDB, and the app
//     loads no third-party scripts, so the practical risk is equal.
//   - Keeping the short-lived ID token out of storage shrinks the window in
//     which a stolen stored value is directly usable (1h vs indefinite).
//   - Cost: one extra refresh POST on every cold start (cheap, ~1 round trip).
//   - Refresh token theft is still a full-account compromise — same as the JS
//     SDK. Mitigation is Firebase-side (revoke on password change / sign-out
//     everywhere), not storage-side. Do NOT store tokens in a cookie the WASM
//     cannot read, and do NOT invent a custom encryption scheme here.
//   - sessionStorage instead of localStorage = sign-in lost on tab close;
//     rejected: technicians open/close the app across shifts and expect to
//     stay signed in (live app behaviour: instant auto-login).
pub mod token_store {
    use super::Session;

    /// localStorage key. Namespaced so the spike never collides with the live app.
    pub const KEY: &str = "benteler-rust-spike:refresh-token:v1";
    /// Companion key holding uid + email for display before the first refresh.
    pub const META_KEY: &str = "benteler-rust-spike:refresh-meta:v1";

    #[cfg(target_arch = "wasm32")]
    pub fn persist(session: &Session) {
        use gloo_storage::{LocalStorage, Storage};
        let _ = LocalStorage::set(KEY, session.refresh_token.clone());
        let meta = serde_json::json!({ "uid": session.uid, "email": session.email });
        let _ = LocalStorage::set(META_KEY, meta.to_string());
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn persist(_session: &Session) {}

    /// Returns `(refresh_token, uid, email)` when stored, else `None`.
    #[cfg(target_arch = "wasm32")]
    pub fn load() -> Option<(String, String, String)> {
        use gloo_storage::{LocalStorage, Storage};
        let token: String = LocalStorage::get(KEY).ok()?;
        let meta: String = LocalStorage::get(META_KEY).unwrap_or_default();
        let parsed: serde_json::Value = serde_json::from_str(&meta).ok()?;
        let uid = parsed.get("uid")?.as_str()?.to_string();
        let email = parsed.get("email")?.as_str()?.to_string();
        Some((token, uid, email))
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load() -> Option<(String, String, String)> {
        None
    }

    #[cfg(target_arch = "wasm32")]
    pub fn clear() {
        use gloo_storage::{LocalStorage, Storage};
        LocalStorage::delete(KEY);
        LocalStorage::delete(META_KEY);
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn clear() {}
}

// ===========================================================================
// Firestore — v1 REST, tagged wire format
// ===========================================================================

/// Firestore's JSON wire format tags every value:
///   {"stringValue": "x"}  {"integerValue": "42"}   <- integers are STRINGS
///   {"booleanValue": true}  {"doubleValue": 1.5}
///   {"timestampValue": "2026-12-26T15:00:00.000000Z"}  (RFC 3339, µs precision)
///   {"nullValue": null}
///   {"arrayValue": {"values": [...]}}  {"mapValue": {"fields": {...}}}
///   {"referenceValue": "projects/.../documents/users/abc"}
///   {"bytesValue": "<base64>"}  {"geoPointValue": {"latitude":..,"longitude":..}}
/// A server timestamp write is NOT a timestampValue: in a commit/write it is
/// a transform — {"transform": {"fieldTransforms": [{"fieldPath": "serverUpdatedAt",
/// "setToServerValue": "REQUEST_TIME"}]}} — see build_commit_body().
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum FsValue {
    #[serde(rename = "nullValue")]
    Null(()),
    #[serde(rename = "booleanValue")]
    Bool(bool),
    /// Serialised as a JSON string by the API ("42"), NOT a JSON number.
    #[serde(rename = "integerValue")]
    Int(String),
    #[serde(rename = "doubleValue")]
    Double(f64),
    #[serde(rename = "stringValue")]
    Str(String),
    #[serde(rename = "timestampValue")]
    Timestamp(String), // RFC 3339
    #[serde(rename = "arrayValue")]
    Array { values: Vec<FsValue> },
    #[serde(rename = "mapValue")]
    Map { fields: HashMap<String, FsValue> },
}

impl FsValue {
    pub fn s(v: impl Into<String>) -> Self {
        FsValue::Str(v.into())
    }
    pub fn i(v: i64) -> Self {
        FsValue::Int(v.to_string())
    }
    pub fn b(v: bool) -> Self {
        FsValue::Bool(v)
    }
    pub fn ts_rfc3339(v: impl Into<String>) -> Self {
        FsValue::Timestamp(v.into())
    }
    pub fn null() -> Self {
        FsValue::Null(())
    }
}

/// A Firestore document as returned by the REST API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsDocument {
    /// Full resource name: projects/{p}/databases/(default)/documents/{path}
    pub name: String,
    #[serde(default)]
    pub fields: HashMap<String, FsValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_time: Option<String>,
}

impl FsDocument {
    /// Document ID = last segment of `name`.
    pub fn id(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or("")
    }
    pub fn get_str(&self, field: &str) -> Option<&str> {
        match self.fields.get(field) {
            Some(FsValue::Str(s)) => Some(s),
            _ => None,
        }
    }
    pub fn get_int(&self, field: &str) -> Option<i64> {
        match self.fields.get(field) {
            Some(FsValue::Int(s)) => s.parse().ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum FsError {
    #[error("unauthenticated — token expired or revoked (HTTP 401)")]
    Unauthenticated, // caller: refresh once, retry once, then sign out
    #[error("permission denied — Firestore rules rejected this (HTTP 403)")]
    PermissionDenied, // rules bug or wrong role — surface, do not retry
    #[error("not found: {0} (HTTP 404)")]
    NotFound(String),
    #[error("failed precondition: {0} (HTTP 400/412)")]
    FailedPrecondition(String), // e.g. bad query, missing composite index
    #[error("network error: {0}")]
    Network(String),
    #[error("firebase error {code}: {message}")]
    Firebase { code: u16, message: String },
}

impl From<AuthError> for FsError {
    fn from(e: AuthError) -> Self {
        match e {
            AuthError::SessionExpired => FsError::Unauthenticated,
            AuthError::Network(m) => FsError::Network(m),
            AuthError::BadCredentials => FsError::Unauthenticated,
            other => FsError::Network(other.to_string()),
        }
    }
}

fn fs_error_from_http(resp: &HttpResponse, path: &str) -> FsError {
    let message = serde_json::from_str::<FirebaseErrorBody>(&resp.body)
        .map(|b| b.error.message)
        .unwrap_or_else(|_| resp.body.chars().take(300).collect());
    match resp.status {
        401 => FsError::Unauthenticated,
        403 => FsError::PermissionDenied,
        404 => FsError::NotFound(path.to_string()),
        400 | 412 => FsError::FailedPrecondition(message),
        code => FsError::Firebase { code, message },
    }
}

/// One write inside a `:commit` (atomic batch). Mirrors the live app's
/// deterministic upsert: fixed document ID, `update` with a full field set.
#[derive(Debug, Clone)]
pub struct FsWrite {
    /// `{"update": {"name": "...", "fields": {...}}}` (+ optional updateMask).
    pub update: Option<FsDocument>,
    /// `{"delete": "projects/.../documents/..."}` — Admin tombstones.
    pub delete: Option<String>,
    /// Document a server-timestamp transform applies to. When set together
    /// with `server_timestamp_fields`, the builder emits a sibling
    /// `{"transform": {...}}` entry in the same commit.
    pub transform_document: Option<String>,
    /// Fields to set to the server time, e.g. `["serverUpdatedAt"]`.
    pub server_timestamp_fields: Vec<String>,
}

impl FsWrite {
    pub fn update(doc: FsDocument) -> Self {
        Self {
            update: Some(doc),
            delete: None,
            transform_document: None,
            server_timestamp_fields: vec![],
        }
    }
    /// Upsert + server timestamp in one atomic commit (the live app's
    /// deterministic upsert shape).
    pub fn update_with_server_ts(doc: FsDocument, ts_fields: &[&str]) -> Self {
        let name = doc.name.clone();
        Self {
            update: Some(doc),
            delete: None,
            transform_document: Some(name),
            server_timestamp_fields: ts_fields.iter().map(|s| s.to_string()).collect(),
        }
    }
    pub fn delete(name: String) -> Self {
        Self {
            update: None,
            delete: Some(name),
            transform_document: None,
            server_timestamp_fields: vec![],
        }
    }
}

/// Build the exact `:commit` request body from a list of writes — pure,
/// unit-tested. Shape:
///   {"writes": [
///      {"update": {"name": "<doc>", "fields": {...}}},
///      {"transform": {"document": "<doc>",
///         "fieldTransforms": [{"fieldPath": "serverUpdatedAt",
///                              "setToServerValue": "REQUEST_TIME"}]}},
///      {"delete": "<doc>"}
///   ]}
pub fn build_commit_body(writes: &[FsWrite]) -> serde_json::Value {
    let mut entries: Vec<serde_json::Value> = Vec::new();
    for w in writes {
        if let Some(doc) = &w.update {
            entries.push(serde_json::json!({ "update": doc }));
        }
        if let Some(doc_name) = &w.transform_document {
            if !w.server_timestamp_fields.is_empty() {
                let transforms: Vec<serde_json::Value> = w
                    .server_timestamp_fields
                    .iter()
                    .map(|f| {
                        serde_json::json!({
                            "fieldPath": f,
                            "setToServerValue": "REQUEST_TIME",
                        })
                    })
                    .collect();
                entries.push(serde_json::json!({
                    "transform": {
                        "document": doc_name,
                        "fieldTransforms": transforms,
                    }
                }));
            }
        }
        if let Some(name) = &w.delete {
            entries.push(serde_json::json!({ "delete": name }));
        }
    }
    serde_json::json!({ "writes": entries })
}

/// Parse a `:runQuery` response body.
///
/// Bug 2 fix: the real Firestore API returns a pretty-printed JSON **array**
/// (`[{\n  "readTime": ...\n}]`, empty result is 50 bytes), NOT the
/// newline-delimited stream the mock returns. The old parser split the body
/// into lines and parsed each as one object, so line 2 (a bare `{`) failed
/// with `EOF while parsing an object at line 1 column 2`.
///
/// Order: (1) whole body as a JSON array; (2) whole body as a single JSON
/// object; (3) NDJSON lines (mock / streaming shape). Only entries carrying
/// a `document` are kept; `readTime`-only entries are metadata.
pub fn parse_run_query_body(body: &str) -> Result<Vec<FsDocument>, FsError> {
    fn doc_from_value(v: &serde_json::Value) -> Result<Option<FsDocument>, FsError> {
        match v.get("document") {
            Some(doc_v) => Ok(Some(
                serde_json::from_value(doc_v.clone())
                    .map_err(|e| FsError::Network(e.to_string()))?,
            )),
            None => Ok(None),
        }
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    // (1) JSON array — the real API shape.
    if trimmed.starts_with('[') {
        let arr: Vec<serde_json::Value> =
            serde_json::from_str(trimmed).map_err(|e| FsError::Network(e.to_string()))?;
        let mut docs = Vec::new();
        for v in &arr {
            if let Some(doc) = doc_from_value(v)? {
                docs.push(doc);
            }
        }
        return Ok(docs);
    }
    // (2) Single JSON object (whole body).
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if v.is_object() {
            let mut docs = Vec::new();
            if let Some(doc) = doc_from_value(&v)? {
                docs.push(doc);
            }
            return Ok(docs);
        }
    }
    // (3) NDJSON lines — mock / streaming shape.
    let mut docs = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: serde_json::Value =
            serde_json::from_str(line).map_err(|e| FsError::Network(e.to_string()))?;
        if let Some(doc) = doc_from_value(&v)? {
            docs.push(doc);
        }
    }
    Ok(docs)
}

#[derive(Debug, Clone)]
pub struct FirestoreClient {
    pub config: FirebaseConfig,
}

impl FirestoreClient {
    pub fn new(config: FirebaseConfig) -> Self {
        Self { config }
    }

    pub fn doc_url(&self, path: &str) -> String {
        format!("{}/{}", self.config.firestore_base(), path)
    }

    /// Bug 1 fix: Firestore **resource name** for a document path, e.g.
    /// `projects/{p}/databases/(default)/documents/spike/test-1`.
    /// This is what `:commit` (and `delete`/`transform` document fields)
    /// require. It is deliberately distinct from `doc_url()`, which returns
    /// a full HTTPS URL for the HTTP endpoint — sending that URL as a
    /// document name fails with `lacks "projects" at index 0` (HTTP 400).
    pub fn doc_resource_name(&self, path: &str) -> String {
        format!(
            "projects/{}/databases/(default)/documents/{path}",
            self.config.project_id
        )
    }

    /// GET .../documents/{path} — 200 FsDocument; 404 -> NotFound.
    pub async fn read_doc(&self, id_token: &str, path: &str) -> Result<FsDocument, FsError> {
        let resp = http_request("GET", &self.doc_url(path), None, None, Some(id_token))
            .await
            .map_err(FsError::Network)?;
        if resp.status == 200 {
            serde_json::from_str(&resp.body).map_err(|e| FsError::Network(e.to_string()))
        } else {
            Err(fs_error_from_http(&resp, path))
        }
    }

    /// Upsert a whole document (PATCH with no updateMask = replace fields).
    /// Prefer :commit for multi-doc atomicity (see commit()).
    /// Server timestamps: PATCH cannot set REQUEST_TIME; use commit() with a
    /// transform when serverUpdatedAt must be server-set.
    pub async fn write_doc(
        &self,
        id_token: &str,
        path: &str,
        fields: HashMap<String, FsValue>,
    ) -> Result<FsDocument, FsError> {
        let body = serde_json::json!({ "fields": fields }).to_string();
        let resp = http_request(
            "PATCH",
            &self.doc_url(path),
            Some("application/json"),
            Some(&body),
            Some(id_token),
        )
        .await
        .map_err(FsError::Network)?;
        if resp.status == 200 {
            serde_json::from_str(&resp.body).map_err(|e| FsError::Network(e.to_string()))
        } else {
            Err(fs_error_from_http(&resp, path))
        }
    }

    /// POST .../documents:commit — atomic batch (all writes succeed or none).
    /// Returns commitTime (RFC 3339).
    pub async fn commit(&self, id_token: &str, writes: Vec<FsWrite>) -> Result<String, FsError> {
        let body = build_commit_body(&writes).to_string();
        let url = format!("{}:commit", self.config.firestore_base());
        let resp = http_request(
            "POST",
            &url,
            Some("application/json"),
            Some(&body),
            Some(id_token),
        )
        .await
        .map_err(FsError::Network)?;
        if resp.status == 200 {
            let v: serde_json::Value =
                serde_json::from_str(&resp.body).map_err(|e| FsError::Network(e.to_string()))?;
            Ok(v.get("commitTime")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string())
        } else {
            Err(fs_error_from_http(&resp, ":commit"))
        }
    }

    /// POST .../documents:runQuery — structured query (see run_query body in
    /// README). Response is a newline-delimited stream of objects.
    /// Keep spike queries single-field + orderBy serverUpdatedAt to avoid
    /// composite-index FAILED_PRECONDITION errors.
    pub async fn run_query(
        &self,
        id_token: &str,
        query_json: serde_json::Value,
    ) -> Result<Vec<FsDocument>, FsError> {
        let url = format!("{}:runQuery", self.config.firestore_base());
        let resp = http_request(
            "POST",
            &url,
            Some("application/json"),
            Some(&query_json.to_string()),
            Some(id_token),
        )
        .await
        .map_err(FsError::Network)?;
        if resp.status == 200 {
            parse_run_query_body(&resp.body)
        } else {
            Err(fs_error_from_http(&resp, ":runQuery"))
        }
    }

    /// GET .../documents/{collection}?pageSize=N — simple list.
    pub async fn list_docs(
        &self,
        id_token: &str,
        collection: &str,
        page_size: u32,
    ) -> Result<Vec<FsDocument>, FsError> {
        let url = format!("{}?pageSize={}", self.doc_url(collection), page_size);
        let resp = http_request("GET", &url, None, None, Some(id_token))
            .await
            .map_err(FsError::Network)?;
        if resp.status == 200 {
            #[derive(Deserialize)]
            struct ListResp {
                #[serde(default)]
                documents: Vec<FsDocument>,
            }
            let parsed: ListResp =
                serde_json::from_str(&resp.body).map_err(|e| FsError::Network(e.to_string()))?;
            Ok(parsed.documents)
        } else {
            Err(fs_error_from_http(&resp, collection))
        }
    }
}

// ===========================================================================
// Backend — one switch for real-vs-mock, with 401 refresh-once-and-retry.
// The UI only ever talks to `Backend`; the mode is decided at boot from
// whether a real firebase-config.json is present.
// ===========================================================================

/// Bug 3 fix — `Backend` is now a struct, not an enum, and every method
/// takes `&self`. The mode lives behind one short async mutex; the auth
/// session lives behind its own short mutex. Callers (app.rs) hold NO outer
/// mutex at all, so no lock is ever held across an awaited network call:
/// each method clones the handles it needs (auth Arc, FirestoreClient,
/// config) under a brief lock, drops the lock, and only then does HTTP.
/// The auth mutex is locked only to clone or store a session — never
/// across a fetch. Combined with the 15 s fetch timeout in `http_request`,
/// a stalled refresh now fails fast and the UI falls back to the login form
/// instead of hanging with the log stuck at "trying session restore…".
enum BackendInner {
    Real {
        auth: Arc<futures::lock::Mutex<AuthClient>>,
        fs: FirestoreClient,
        config: FirebaseConfig,
    },
    Mock,
}

pub struct Backend {
    inner: futures::lock::Mutex<BackendInner>,
}

impl Backend {
    pub fn real(config: FirebaseConfig) -> Self {
        Self {
            inner: futures::lock::Mutex::new(BackendInner::Real {
                auth: Arc::new(futures::lock::Mutex::new(AuthClient::new(
                    config.clone(),
                ))),
                fs: FirestoreClient::new(config.clone()),
                config,
            }),
        }
    }

    pub fn mock() -> Self {
        mock::seed();
        Self {
            inner: futures::lock::Mutex::new(BackendInner::Mock),
        }
    }

    /// Switch a mock backend to real mode at boot (replaces the old
    /// `*backend = Backend::real(cfg)` assignment, which needed `&mut` and
    /// therefore an outer mutex held by the caller).
    pub async fn switch_to_real(&self, config: FirebaseConfig) {
        let mut inner = self.inner.lock().await;
        *inner = BackendInner::Real {
            auth: Arc::new(futures::lock::Mutex::new(AuthClient::new(
                config.clone(),
            ))),
            fs: FirestoreClient::new(config.clone()),
            config,
        };
    }

    pub async fn mode(&self) -> &'static str {
        match &*self.inner.lock().await {
            BackendInner::Real { .. } => "real",
            BackendInner::Mock => "mock",
        }
    }

    /// Clone the real-mode handles under a brief lock, then drop the lock.
    /// Returns `None` in mock mode. Every network call below starts from
    /// these clones, never from a held guard.
    async fn real_handles(
        &self,
    ) -> Option<(
        Arc<futures::lock::Mutex<AuthClient>>,
        FirestoreClient,
        FirebaseConfig,
    )> {
        match &*self.inner.lock().await {
            BackendInner::Real { auth, fs, config } => {
                Some((auth.clone(), fs.clone(), config.clone()))
            }
            BackendInner::Mock => None,
        }
    }

    /// Full Firestore resource name for a document path, e.g.
    /// `projects/{p}/databases/(default)/documents/spike/test-1`.
    /// Bug 1 fix: real mode now uses `doc_resource_name()`, NOT `doc_url()`
    /// (a full HTTPS URL), which `:commit` rejects with
    /// `lacks "projects" at index 0`.
    pub async fn doc_full_name(&self, path: &str) -> String {
        match self.real_handles().await {
            Some((_, fs, _)) => fs.doc_resource_name(path),
            None => format!(
                "projects/benteler-rust-spike/databases/(default)/documents/{path}"
            ),
        }
    }

    pub async fn session(&self) -> Option<Session> {
        match self.real_handles().await {
            Some((auth, _, _)) => auth.lock().await.session.clone(),
            None => mock::current_session(),
        }
    }

    /// Store a session under a brief auth lock (no network while held).
    async fn store_session(&self, session: Session) {
        if let Some((auth, _, _)) = self.real_handles().await {
            auth.lock().await.session = Some(session);
        }
    }

    /// Usable ID token: fresh token from the stored session, or a refresh
    /// done entirely outside any lock (refresh token cloned first, network
    /// second, store third). `force` always refreshes (401 retry path).
    async fn id_token(&self, force: bool) -> Result<String, AuthError> {
        let (auth, _, config) = self
            .real_handles()
            .await
            .ok_or(AuthError::SessionExpired)?;
        let stored = auth.lock().await.session.clone();
        let sess = stored.ok_or(AuthError::SessionExpired)?;
        if !force && !sess.needs_refresh(now_ms()) {
            return Ok(sess.id_token.clone());
        }
        let (rt, email) = (sess.refresh_token.clone(), sess.email.clone());
        drop(sess);
        // No lock held across this network call.
        let new_sess = refresh_http(&config, &rt, &email).await?;
        let token = new_sess.id_token.clone();
        auth.lock().await.session = Some(new_sess);
        Ok(token)
    }

    pub async fn sign_in(&self, email: &str, password: &str) -> Result<Session, AuthError> {
        match self.real_handles().await {
            Some((_, _, config)) => {
                // Network first, no lock held; store under a brief lock after.
                let sess = sign_in_http(&config, email, password).await?;
                self.store_session(sess.clone()).await;
                Ok(sess)
            }
            None => mock::mock_sign_in(email, password),
        }
    }

    /// Boot restore from the persisted refresh token. Mock mode has nothing
    /// persisted across reloads (in-memory only) — always errors there.
    /// On a hung/stalled refresh the 15 s fetch timeout fires and this
    /// returns an error, so the caller shows the login form (no 60 s+ hang).
    pub async fn restore(&self) -> Result<Session, AuthError> {
        let (token, _uid, email) =
            token_store::load().ok_or(AuthError::SessionExpired)?;
        let (_, _, config) = self
            .real_handles()
            .await
            .ok_or(AuthError::SessionExpired)?;
        let sess = refresh_http(&config, &token, &email).await?;
        self.store_session(sess.clone()).await;
        Ok(sess)
    }

    pub async fn sign_out(&self) {
        if let Some((auth, _, _)) = self.real_handles().await {
            auth.lock().await.sign_out();
        } else {
            mock::mock_sign_out();
        }
    }

    /// Role string for a UID (`users/{uid}.role`). Mock reads the seeded doc.
    pub async fn role_for_uid(&self, uid: &str) -> Option<String> {
        if self.real_handles().await.is_some() {
            let path = format!("users/{uid}");
            self.read_doc(&path)
                .await
                .ok()?
                .get_str("role")
                .map(|s| s.to_string())
        } else {
            mock::role_for_uid(uid).map(|s| s.to_string())
        }
    }

    /// Read with 401 refresh-once-and-retry (real mode). On the second 401
    /// the session is cleared — the UI must show the login form again.
    pub async fn read_doc(&self, path: &str) -> Result<FsDocument, FsError> {
        match self.real_handles().await {
            None => mock::mock_read(path),
            Some((_, fs, _)) => {
                let token = self.id_token(false).await?;
                match fs.read_doc(&token, path).await {
                    Ok(doc) => Ok(doc),
                    Err(FsError::Unauthenticated) => {
                        let token2 = self.id_token(true).await?;
                        fs.read_doc(&token2, path).await
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    /// Atomic commit (upsert + server-timestamp transform), same 401 retry.
    /// Returns commitTime.
    pub async fn commit(&self, writes: Vec<FsWrite>) -> Result<String, FsError> {
        match self.real_handles().await {
            None => mock::mock_commit(&writes),
            Some((_, fs, _)) => {
                let token = self.id_token(false).await?;
                match fs.commit(&token, writes.clone()).await {
                    Ok(t) => Ok(t),
                    Err(FsError::Unauthenticated) => {
                        let token2 = self.id_token(true).await?;
                        fs.commit(&token2, writes).await
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    /// Structured query, same 401 retry.
    pub async fn run_query(
        &self,
        query_json: serde_json::Value,
    ) -> Result<Vec<FsDocument>, FsError> {
        match self.real_handles().await {
            None => mock::mock_query(&query_json),
            Some((_, fs, _)) => {
                let token = self.id_token(false).await?;
                match fs.run_query(&token, query_json.clone()).await {
                    Ok(docs) => Ok(docs),
                    Err(FsError::Unauthenticated) => {
                        let token2 = self.id_token(true).await?;
                        fs.run_query(&token2, query_json).await
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }
}

// ===========================================================================
// Live-room updates — POLLING (recommended for the spike; see README)
// ===========================================================================

/// Poller: re-reads a document (or runQuery) on an interval, compares the
/// server `updateTime` / the app's own `serverUpdatedAt` field, and only
/// notifies when something actually changed. Backoff on errors / offline.
///
/// Interval policy (spike defaults — tune with real usage data):
///   foreground + visible tab:  every 15s
///   foreground + hidden tab:   every 60s (browsers throttle timers anyway)
///   offline / error:           exponential backoff 15s -> 30s -> 60s -> 120s (cap)
///   on `visibilitychange` to visible / on `online` event: poll immediately.
pub struct Poller {
    pub interval_ms: u64,
    pub backoff_ms: u64,
    pub last_update_time: Option<String>,
}

impl Poller {
    pub fn new() -> Self {
        Self {
            interval_ms: 15_000,
            backoff_ms: 15_000,
            last_update_time: None,
        }
    }
    /// Returns true when the freshly fetched doc differs from the last seen.
    /// Compare `update_time` first (cheap), fall back to the app's
    /// `serverUpdatedAt` field when present (the live app's own rule).
    pub fn changed(&mut self, doc: &FsDocument) -> bool {
        let current = doc
            .fields
            .get("serverUpdatedAt")
            .and_then(|v| match v {
                FsValue::Timestamp(t) => Some(t.clone()),
                _ => None,
            })
            .or_else(|| doc.update_time.clone());
        let changed = current.as_deref() != self.last_update_time.as_deref();
        if changed {
            self.last_update_time = current;
        }
        changed
    }
    pub fn on_error(&mut self) {
        self.backoff_ms = (self.backoff_ms * 2).min(120_000);
    }
    pub fn on_success(&mut self) {
        self.backoff_ms = 15_000;
    }
}

// ===========================================================================
// Mock / local backend — runs the UI flow with NO Firebase config
// ===========================================================================

/// In-memory fake implementing the same operations the real clients expose,
/// so the login -> read -> write -> poll flow can be verified in a browser
/// (Trunk + Chromium) before Adam supplies any Firebase config.
/// Enabled automatically when `firebase-config.json` is absent/unparseable;
/// the UI shows a permanent "MOCK MODE — no real Firebase" banner.
/// Mock users (test-only, documented in FIREBASE_SETUP.md §6):
///   admin@test.local / Test123456  (role Admin)
///   manager@test.local / Test123456 (role Manager)
///   tech@test.local / Test123456    (role Technician)
/// No tokens are real; Session fields are filled with "mock-..." placeholders.
pub mod mock {
    use super::*;
    use std::cell::RefCell;

    /// (email, password, uid, role, name, matricule)
    pub const USERS: &[(&str, &str, &str, &str, &str, &str)] = &[
        (
            "admin@test.local",
            "Test123456",
            "mock-admin",
            "Admin",
            "Test Admin",
            "001",
        ),
        (
            "manager@test.local",
            "Test123456",
            "mock-manager",
            "Manager",
            "Test Manager",
            "002",
        ),
        (
            "tech@test.local",
            "Test123456",
            "mock-tech",
            "Technician",
            "Test Tech",
            "003",
        ),
    ];

    thread_local! {
        static DOCS: RefCell<HashMap<String, FsDocument>> = RefCell::new(HashMap::new());
        static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    }

    fn doc_name(path: &str) -> String {
        format!("projects/benteler-rust-spike/databases/(default)/documents/{path}")
    }

    fn put_doc(path: &str, fields: HashMap<String, FsValue>) -> FsDocument {
        let now = now_iso();
        let doc = FsDocument {
            name: doc_name(path),
            fields,
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        DOCS.with(|d| {
            d.borrow_mut().insert(path.to_string(), doc.clone());
        });
        doc
    }

    pub fn seed() {
        DOCS.with(|d| d.borrow_mut().clear());
        SESSION.with(|s| *s.borrow_mut() = None);
        for (_, _, uid, role, name, matricule) in USERS {
            let mut fields = HashMap::new();
            fields.insert("role".to_string(), FsValue::s(*role));
            fields.insert("name".to_string(), FsValue::s(*name));
            fields.insert("matricule".to_string(), FsValue::s(*matricule));
            put_doc(&format!("users/{uid}"), fields);
        }
        let mut fields = HashMap::new();
        fields.insert("shift".to_string(), FsValue::s("1"));
        fields.insert("date".to_string(), FsValue::s("2026-12-26"));
        fields.insert("status".to_string(), FsValue::s("draft"));
        fields.insert("serverUpdatedAt".to_string(), FsValue::ts_rfc3339(now_iso()));
        put_doc("audits/2026-12-26-shift1", fields);
    }

    pub fn current_session() -> Option<Session> {
        SESSION.with(|s| s.borrow().clone())
    }

    pub fn mock_sign_out() {
        SESSION.with(|s| *s.borrow_mut() = None);
    }

    /// Mock sign-in: accepts only the three mock users above; anything else
    /// -> AuthError::BadCredentials. Returns a Session with mock tokens.
    pub fn mock_sign_in(email: &str, password: &str) -> Result<Session, AuthError> {
        for (em, pw, uid, _role, _name, _mat) in USERS {
            if *em == email {
                if *pw != password {
                    return Err(AuthError::BadCredentials);
                }
                let session = Session {
                    uid: uid.to_string(),
                    email: email.to_string(),
                    id_token: "mock-id-token".to_string(),
                    refresh_token: "mock-refresh-token".to_string(),
                    expires_at_ms: now_ms() + 3_600_000,
                };
                SESSION.with(|s| *s.borrow_mut() = Some(session.clone()));
                return Ok(session);
            }
        }
        Err(AuthError::BadCredentials)
    }

    pub fn role_for_uid(uid: &str) -> Option<&'static str> {
        USERS
            .iter()
            .find(|u| u.2 == uid)
            .map(|u| u.3)
    }

    /// Mock read over the thread-local HashMap.
    pub fn mock_read(path: &str) -> Result<FsDocument, FsError> {
        DOCS.with(|d| {
            d.borrow()
                .get(path)
                .cloned()
                .ok_or_else(|| FsError::NotFound(path.to_string()))
        })
    }

    /// Mock upsert: stamps `update_time` + `serverUpdatedAt` from the local
    /// clock so the Poller sees changes exactly as it would against real
    /// Firestore.
    pub fn mock_write(path: &str, fields: HashMap<String, FsValue>) -> Result<FsDocument, FsError> {
        let now = now_iso();
        let mut fields = fields;
        fields.insert(
            "serverUpdatedAt".to_string(),
            FsValue::ts_rfc3339(now.clone()),
        );
        let existing = DOCS.with(|d| d.borrow().get(path).cloned());
        let doc = FsDocument {
            name: doc_name(path),
            fields,
            create_time: existing
                .as_ref()
                .and_then(|d| d.create_time.clone())
                .or_else(|| Some(now.clone())),
            update_time: Some(now),
        };
        DOCS.with(|d| {
            d.borrow_mut().insert(path.to_string(), doc.clone());
        });
        Ok(doc)
    }

    /// Mock commit: applies updates, then server-timestamp transforms
    /// (sets the named fields to the local clock), then deletes.
    pub fn mock_commit(writes: &[FsWrite]) -> Result<String, FsError> {
        let now = now_iso();
        for w in writes {
            if let Some(doc) = &w.update {
                let path = doc
                    .name
                    .split("/documents/")
                    .nth(1)
                    .unwrap_or(&doc.name)
                    .to_string();
                mock_write(&path, doc.fields.clone())?;
            }
            if let Some(doc_name) = &w.transform_document {
                if !w.server_timestamp_fields.is_empty() {
                    let path = doc_name
                        .split("/documents/")
                        .nth(1)
                        .unwrap_or(doc_name)
                        .to_string();
                    DOCS.with(|d| {
                        if let Some(existing) = d.borrow_mut().get_mut(&path) {
                            for f in &w.server_timestamp_fields {
                                existing
                                    .fields
                                    .insert(f.clone(), FsValue::ts_rfc3339(now.clone()));
                            }
                            existing.update_time = Some(now.clone());
                        }
                    });
                }
            }
            if let Some(name) = &w.delete {
                let path = name
                    .split("/documents/")
                    .nth(1)
                    .unwrap_or(name)
                    .to_string();
                DOCS.with(|d| {
                    d.borrow_mut().remove(&path);
                });
            }
        }
        Ok(now)
    }

    /// Mock structured query: supports the spike's query shape —
    /// `structuredQuery.from[0].collectionId` + optional single fieldFilter
    /// EQUAL + optional orderBy + limit. Anything else falls back to listing
    /// the whole collection.
    pub fn mock_query(query_json: &serde_json::Value) -> Result<Vec<FsDocument>, FsError> {
        let sq = query_json
            .get("structuredQuery")
            .ok_or_else(|| FsError::FailedPrecondition("missing structuredQuery".into()))?;
        let collection = sq
            .get("from")
            .and_then(|f| f.as_array())
            .and_then(|a| a.first())
            .and_then(|f| f.get("collectionId"))
            .and_then(|c| c.as_str())
            .ok_or_else(|| FsError::FailedPrecondition("missing from.collectionId".into()))?;
        let prefix = format!("{collection}/");
        let mut docs: Vec<FsDocument> = DOCS.with(|d| {
            d.borrow()
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix) && !k[prefix.len()..].contains('/'))
                .map(|(_, v)| v.clone())
                .collect()
        });
        // Single EQUAL fieldFilter, if present.
        if let Some(filter) = sq
            .get("where")
            .and_then(|w| w.get("fieldFilter"))
        {
            let field = filter
                .get("field")
                .and_then(|f| f.get("fieldPath"))
                .and_then(|p| p.as_str())
                .unwrap_or("");
            let op = filter.get("op").and_then(|o| o.as_str()).unwrap_or("EQUAL");
            let want = filter.get("value").cloned();
            if op == "EQUAL" {
                if let (Some(want), true) = (want, !field.is_empty()) {
                    let want_v: Option<FsValue> =
                        serde_json::from_value(want).ok();
                    if let Some(want_v) = want_v {
                        docs.retain(|d| d.fields.get(field) == Some(&want_v));
                    }
                }
            }
        }
        // orderBy serverUpdatedAt DESC (the spike's only order).
        let desc = sq
            .get("orderBy")
            .and_then(|o| o.as_array())
            .and_then(|a| a.first())
            .and_then(|o| o.get("direction"))
            .and_then(|d| d.as_str())
            == Some("DESCENDING");
        docs.sort_by(|a, b| {
            let ta = a
                .fields
                .get("serverUpdatedAt")
                .and_then(|v| match v {
                    FsValue::Timestamp(t) => Some(t.clone()),
                    _ => None,
                })
                .or_else(|| a.update_time.clone())
                .unwrap_or_default();
            let tb = b
                .fields
                .get("serverUpdatedAt")
                .and_then(|v| match v {
                    FsValue::Timestamp(t) => Some(t.clone()),
                    _ => None,
                })
                .or_else(|| b.update_time.clone())
                .unwrap_or_default();
            if desc {
                tb.cmp(&ta)
            } else {
                ta.cmp(&tb)
            }
        });
        if let Some(limit) = sq.get("limit").and_then(|l| l.as_u64()) {
            docs.truncate(limit as usize);
        }
        Ok(docs)
    }
}

// ===========================================================================
// Leptos entry point
// ===========================================================================
//
// Phase 1: the UI lives in `crates/app` (`benteler-app`), which depends on
// this crate. The Phase 0 spike UI (`src/app.rs`) was NOT promoted.

// ===========================================================================
// Unit tests — native host only; pure logic + mock backend.
// Anything touching fetch/storage is #[cfg(target_arch = "wasm32")] and is
// NOT covered here (it is covered by the Chromium mock-mode run instead).
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> FirebaseConfig {
        FirebaseConfig {
            api_key: "TEST_KEY".into(),
            auth_domain: "test.firebaseapp.com".into(),
            project_id: "test-project".into(),
            storage_bucket: "test.appspot.com".into(),
            messaging_sender_id: "123".into(),
            app_id: "1:123:web:abc".into(),
        }
    }

    #[test]
    fn fsvalue_int_serializes_as_string() {
        let v = serde_json::to_value(FsValue::i(42)).unwrap();
        assert_eq!(v, serde_json::json!({ "integerValue": "42" }));
        // NOT a JSON number — this is the classic Firestore wire-format bug.
        assert!(v["integerValue"].is_string());
    }

    #[test]
    fn fsvalue_null_shape() {
        let v = serde_json::to_value(FsValue::null()).unwrap();
        assert_eq!(v, serde_json::json!({ "nullValue": null }));
    }

    #[test]
    fn fsvalue_map_roundtrip() {
        let mut fields = HashMap::new();
        fields.insert("name".to_string(), FsValue::s("Front Bumper"));
        fields.insert("nok".to_string(), FsValue::i(3));
        fields.insert("ok".to_string(), FsValue::b(true));
        let mut inner = HashMap::new();
        inner.insert("a".to_string(), FsValue::s("x"));
        fields.insert("meta".to_string(), FsValue::Map { fields: inner });
        fields.insert(
            "when".to_string(),
            FsValue::ts_rfc3339("2026-12-26T15:00:00.000000Z"),
        );
        let json = serde_json::to_string(&fields).unwrap();
        let back: HashMap<String, FsValue> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, fields);
    }

    #[test]
    fn fsdocument_id_and_getters() {
        let doc = FsDocument {
            name: "projects/p/databases/(default)/documents/audits/shift1".into(),
            fields: [("shift".to_string(), FsValue::s("1"))]
                .into_iter()
                .collect(),
            create_time: None,
            update_time: Some("2026-12-26T15:00:00Z".into()),
        };
        assert_eq!(doc.id(), "shift1");
        assert_eq!(doc.get_str("shift"), Some("1"));
        assert_eq!(doc.get_str("missing"), None);
    }

    #[test]
    fn session_needs_refresh_boundary() {
        let s = Session {
            uid: "u".into(),
            email: "e".into(),
            id_token: "t".into(),
            refresh_token: "r".into(),
            expires_at_ms: 1_000_000,
        };
        assert!(!s.needs_refresh(1_000_000 - 60_001)); // >60s left
        assert!(s.needs_refresh(1_000_000 - 60_000)); // exactly 60s left
        assert!(s.needs_refresh(1_000_001)); // expired
    }

    #[test]
    fn auth_error_mapping() {
        let mk = |msg: &str| FirebaseErrorBody {
            error: FirebaseErrorDetail {
                code: 400,
                message: msg.to_string(),
                status: None,
            },
        };
        assert!(matches!(
            map_auth_error(&mk("INVALID_LOGIN_CREDENTIALS")),
            AuthError::BadCredentials
        ));
        assert!(matches!(
            map_auth_error(&mk("INVALID_PASSWORD : something")),
            AuthError::BadCredentials
        ));
        assert!(matches!(
            map_auth_error(&mk("TOO_MANY_ATTEMPTS_TRY_LATER")),
            AuthError::TooManyAttempts
        ));
        assert!(matches!(
            map_auth_error(&mk("INVALID_REFRESH_TOKEN")),
            AuthError::SessionExpired
        ));
        assert!(matches!(
            map_auth_error(&mk("SOME_NEW_ERROR")),
            AuthError::Firebase { .. }
        ));
    }

    #[test]
    fn sign_in_and_refresh_bodies() {
        let b = sign_in_body("a@b.c", "pw");
        let v: serde_json::Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["email"], "a@b.c");
        assert_eq!(v["returnSecureToken"], true);
        assert_eq!(
            refresh_body("tok+en/=="),
            "grant_type=refresh_token&refresh_token=tok%2Ben%2F%3D%3D"
        );
    }

    #[test]
    fn commit_body_shape() {
        let doc = FsDocument {
            name: "projects/p/databases/(default)/documents/spike/test-1".into(),
            fields: [("msg".to_string(), FsValue::s("hi"))]
                .into_iter()
                .collect(),
            create_time: None,
            update_time: None,
        };
        let body = build_commit_body(&[FsWrite::update_with_server_ts(
            doc,
            &["serverUpdatedAt"],
        )]);
        assert_eq!(
            body,
            serde_json::json!({
                "writes": [
                    { "update": {
                        "name": "projects/p/databases/(default)/documents/spike/test-1",
                        "fields": { "msg": { "stringValue": "hi" } }
                    }},
                    { "transform": {
                        "document": "projects/p/databases/(default)/documents/spike/test-1",
                        "fieldTransforms": [
                            { "fieldPath": "serverUpdatedAt", "setToServerValue": "REQUEST_TIME" }
                        ]
                    }}
                ]
            })
        );
    }

    #[test]
    fn run_query_body_parsing() {
        let body = "{\"document\":{\"name\":\"projects/p/databases/(default)/documents/audits/a\",\"fields\":{\"shift\":{\"stringValue\":\"1\"}}}}\n{\"readTime\":\"2026-12-26T15:00:00Z\"}\n{\"document\":{\"name\":\"projects/p/databases/(default)/documents/audits/b\",\"fields\":{}}}\n";
        let docs = parse_run_query_body(body).unwrap();
        assert_eq!(docs.len(), 2);
        assert_eq!(docs[0].id(), "a");
        assert_eq!(docs[1].id(), "b");
    }

    #[test]
    fn run_query_body_parsing_json_array() {
        // Bug 2: real Firestore returns a pretty-printed JSON array.
        // Empty result (50 bytes, as captured over REST).
        let empty = "[{\n  \"readTime\": \"2026-12-26T15:00:00Z\"\n}\n]";
        assert_eq!(parse_run_query_body(empty).unwrap().len(), 0);
        assert_eq!(parse_run_query_body("[]").unwrap().len(), 0);
        // One document, pretty-printed array.
        let one = "[\n  {\n    \"document\": {\"name\": \"projects/p/databases/(default)/documents/audits/a\", \"fields\": {\"shift\": {\"stringValue\": \"1\"}}},\n    \"readTime\": \"2026-12-26T15:00:00Z\"\n  },\n  {\n    \"readTime\": \"2026-12-26T15:00:00Z\"\n  }\n]";
        let docs = parse_run_query_body(one).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].id(), "a");
        assert_eq!(docs[0].get_str("shift"), Some("1"));
        // Single bare object still parses.
        let single = "{\"document\":{\"name\":\"projects/p/databases/(default)/documents/audits/z\",\"fields\":{}}}";
        assert_eq!(parse_run_query_body(single).unwrap().len(), 1);
    }

    #[test]
    fn doc_resource_name_is_not_a_url() {
        // Bug 1: :commit needs the resource name, never a full HTTPS URL.
        let c = test_config();
        let fs = FirestoreClient::new(c);
        let name = fs.doc_resource_name("spike/test-1");
        assert_eq!(
            name,
            "projects/test-project/databases/(default)/documents/spike/test-1"
        );
        assert!(!name.starts_with("http"));
        assert_ne!(name, fs.doc_url("spike/test-1"));
        // Backend::doc_full_name returns the same resource name in real mode.
        let backend = Backend::real(FirebaseConfig {
            api_key: "TEST_KEY".into(),
            auth_domain: "test.firebaseapp.com".into(),
            project_id: "test-project".into(),
            storage_bucket: "test.appspot.com".into(),
            messaging_sender_id: "123".into(),
            app_id: "1:123:web:abc".into(),
        });
        let full = futures::executor::block_on(backend.doc_full_name("spike/test-1"));
        assert_eq!(full, name);
        assert!(!full.contains("https://"));
    }

    #[test]
    fn config_urls() {
        let c = test_config();
        assert!(c.auth_base().contains("identitytoolkit.googleapis.com"));
        assert!(c.token_base().contains("securetoken.googleapis.com"));
        assert!(c.firestore_base().contains("test-project"));
    }

    #[test]
    fn poller_change_detection() {
        let mut p = Poller::new();
        let doc = FsDocument {
            name: "x".into(),
            fields: [(
                "serverUpdatedAt".to_string(),
                FsValue::ts_rfc3339("2026-12-26T15:00:00Z"),
            )]
            .into_iter()
            .collect(),
            create_time: None,
            update_time: Some("2026-12-26T15:00:00Z".into()),
        };
        assert!(p.changed(&doc)); // first sighting counts as a change
        assert!(!p.changed(&doc)); // same doc again: no change
        let mut doc2 = doc.clone();
        doc2.fields.insert(
            "serverUpdatedAt".to_string(),
            FsValue::ts_rfc3339("2026-12-26T15:01:00Z"),
        );
        assert!(p.changed(&doc2));
        p.on_error();
        assert_eq!(p.backoff_ms, 30_000);
        p.on_error();
        assert_eq!(p.backoff_ms, 60_000);
        p.on_success();
        assert_eq!(p.backoff_ms, 15_000);
    }

    #[test]
    fn mock_sign_in_and_roundtrip() {
        mock::seed();
        // Unknown user / wrong password.
        assert!(matches!(
            mock::mock_sign_in("nobody@test.local", "Test123456"),
            Err(AuthError::BadCredentials)
        ));
        assert!(matches!(
            mock::mock_sign_in("tech@test.local", "wrong"),
            Err(AuthError::BadCredentials)
        ));
        // Happy path.
        let sess = mock::mock_sign_in("tech@test.local", "Test123456").unwrap();
        assert_eq!(sess.uid, "mock-tech");
        assert_eq!(mock::role_for_uid("mock-tech"), Some("Technician"));
        assert_eq!(mock::role_for_uid("mock-admin"), Some("Admin"));

        // Write + read-back.
        let mut fields = HashMap::new();
        fields.insert("message".to_string(), FsValue::s("hello"));
        fields.insert("counter".to_string(), FsValue::i(1));
        let written = mock::mock_write("spike/test-1", fields).unwrap();
        assert_eq!(written.get_str("message"), Some("hello"));
        assert_eq!(written.get_int("counter"), Some(1));
        assert!(written.fields.contains_key("serverUpdatedAt"));
        let read = mock::mock_read("spike/test-1").unwrap();
        assert_eq!(read.fields, written.fields);

        // Commit with a server-timestamp transform.
        let doc = FsDocument {
            name: "projects/benteler-rust-spike/databases/(default)/documents/spike/test-1"
                .into(),
            fields: [("message".to_string(), FsValue::s("v2"))]
                .into_iter()
                .collect(),
            create_time: None,
            update_time: None,
        };
        let commit_time = mock::mock_commit(&[FsWrite::update_with_server_ts(
            doc,
            &["serverUpdatedAt"],
        )])
        .unwrap();
        assert!(!commit_time.is_empty());
        let read2 = mock::mock_read("spike/test-1").unwrap();
        assert_eq!(read2.get_str("message"), Some("v2"));
        assert!(read2.fields.contains_key("serverUpdatedAt"));

        // Query: seeded audit doc is in `audits`.
        let q = serde_json::json!({
            "structuredQuery": {
                "from": [{ "collectionId": "audits" }],
                "orderBy": [{ "field": { "fieldPath": "serverUpdatedAt" }, "direction": "DESCENDING" }],
                "limit": 10
            }
        });
        let docs = mock::mock_query(&q).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].id(), "2026-12-26-shift1");

        // 404.
        assert!(matches!(
            mock::mock_read("spike/does-not-exist"),
            Err(FsError::NotFound(_))
        ));
    }

    #[test]
    fn now_iso_format() {
        let s = now_iso();
        // "2026-12-26T15:10:00.123Z" — 24 chars, T and Z in place.
        assert_eq!(s.len(), 24);
        assert_eq!(&s[10..11], "T");
        assert_eq!(&s[23..24], "Z");
    }
}
