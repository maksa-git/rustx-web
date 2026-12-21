use anyhow::{anyhow, bail, Context, Result};
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use ring::{
    digest, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::BufReader,
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::{watch, Semaphore};
use tokio_rustls::{rustls, TlsAcceptor};

const SESSION_TTL: Duration = Duration::from_secs(24 * 3600);
const MAX_SESSIONS: usize = 128;
const COOKIE_NAME: &str = "rustx_session";
const ITERATIONS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();
// Keep expensive password work off the supervisor's single-threaded runtime.
static PASSWORD_JOBS: Semaphore = Semaphore::const_new(2);

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut out, "{byte:02x}").unwrap();
    }
    out
}

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("OS randomness unavailable"))?;
    Ok(bytes)
}

pub(crate) fn random_token() -> Result<String> {
    Ok(hex(&random_bytes::<32>()?))
}

pub(crate) fn password_spec(password: &str) -> Result<String> {
    if password.is_empty() {
        return Ok(String::new());
    }
    let salt = hex(&random_bytes::<16>()?);
    let mut hash = [0; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        ITERATIONS,
        salt.as_bytes(),
        password.as_bytes(),
        &mut hash,
    );
    Ok(format!("pbkdf2-sha256:{ITERATIONS}:{salt}:{}", hex(&hash)))
}

fn verify_password(spec: &str, candidate: &str) -> bool {
    if let Some(fields) = spec.strip_prefix("pbkdf2-sha256:") {
        let mut fields = fields.split(':');
        let (Some(rounds), Some(salt), Some(hash), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        let Ok(rounds) = rounds.parse::<NonZeroU32>() else {
            return false;
        };
        if rounds.get() > 2_000_000 || salt.len() != 32 || hash.len() != 64 || !hash.is_ascii() {
            return false;
        }
        let mut expected = [0; 32];
        for (i, byte) in expected.iter_mut().enumerate() {
            let Ok(val) = u8::from_str_radix(&hash[2 * i..2 * i + 2], 16) else {
                return false;
            };
            *byte = val;
        }
        return pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA256,
            rounds,
            salt.as_bytes(),
            candidate.as_bytes(),
            &expected,
        )
        .is_ok();
    }
    // Compatibility with existing installer hashes and raw config values.
    let got = digest::digest(&digest::SHA256, candidate.as_bytes());
    if let Some(expected) = spec.strip_prefix("sha256:") {
        return hex(got.as_ref())
            .as_bytes()
            .ct_eq(expected.trim().to_ascii_lowercase().as_bytes())
            .into();
    }
    got.as_ref()
        .ct_eq(digest::digest(&digest::SHA256, spec.as_bytes()).as_ref())
        .into()
}

pub(crate) async fn password_job<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, StatusCode> {
    let permit = PASSWORD_JOBS
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        job()
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

struct Session {
    expires: Instant,
    lifetime: watch::Sender<()>,
}

/// A session's sender is dropped on logout, eviction or password rotation.
#[derive(Clone)]
pub(crate) struct Grant {
    lifetime: watch::Receiver<()>,
    expires: Option<Instant>,
}

impl Grant {
    pub fn valid(&self) -> bool {
        matches!(self.lifetime.has_changed(), Ok(false))
            && self.expires.is_none_or(|end| Instant::now() < end)
    }

    pub async fn revoked(mut self) {
        if let Some(end) = self.expires {
            let _ = tokio::time::timeout_at(end.into(), self.lifetime.changed()).await;
        } else {
            let _ = self.lifetime.changed().await;
        }
    }
}

pub struct AuthManager {
    password_spec: String,
    sessions: Mutex<HashMap<String, Session>>,
    anonymous: watch::Sender<()>,
    attempts: Mutex<HashMap<IpAddr, (Instant, u8)>>,
    pub tls_active: bool,
}

impl AuthManager {
    pub fn new(password_spec: &str, tls_active: bool) -> Self {
        Self {
            password_spec: password_spec.into(),
            sessions: Mutex::default(),
            anonymous: watch::channel(()).0,
            attempts: Mutex::default(),
            tls_active,
        }
    }

    pub fn enabled(&self) -> bool {
        !self.password_spec.is_empty()
    }

    // Shared across all portal ports. Do not trust client-supplied forwarding
    // headers. Bound both the number of peers and the work for a single peer.
    fn allow_attempt(&self, peer: IpAddr, now: Instant) -> bool {
        const WINDOW: Duration = Duration::from_secs(60);
        let mut attempts = self.attempts.lock().unwrap();
        if attempts.len() >= 1024 && !attempts.contains_key(&peer) {
            attempts.retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
            if attempts.len() >= 1024 {
                return false;
            }
        }
        let entry = attempts.entry(peer).or_insert((now, 0));
        if now.duration_since(entry.0) >= WINDOW {
            *entry = (now, 0);
        }
        if entry.1 >= 10 {
            return false;
        }
        entry.1 += 1;
        true
    }

    pub(crate) fn revoke_all(&self) {
        self.sessions.lock().unwrap().clear();
        self.anonymous.send_replace(());
    }

    fn create_session(&self) -> Result<String> {
        let token = random_token()?;
        let mut sessions = self.sessions.lock().unwrap();
        let now = Instant::now();
        sessions.retain(|_, session| session.expires > now);
        if sessions.len() >= MAX_SESSIONS {
            if let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, s)| s.expires)
                .map(|(k, _)| k.clone())
            {
                sessions.remove(&oldest);
            }
        }
        sessions.insert(
            token.clone(),
            Session {
                expires: now + SESSION_TTL,
                lifetime: watch::channel(()).0,
            },
        );
        Ok(token)
    }

    pub(crate) fn authorize(&self, headers: &HeaderMap) -> Option<Grant> {
        if !self.enabled() {
            return Some(Grant {
                lifetime: self.anonymous.subscribe(),
                expires: None,
            });
        }
        let token = extract_token(headers)?;
        let mut sessions = self.sessions.lock().unwrap();
        let session = sessions.get(token)?;
        if Instant::now() >= session.expires {
            sessions.remove(token);
            return None;
        }
        Some(Grant {
            lifetime: session.lifetime.subscribe(),
            expires: Some(session.expires),
        })
    }

    fn cookie_response(&self, token: &str, body: serde_json::Value) -> Response {
        let secure = if self.tls_active { "; Secure" } else { "" };
        let age = if token.is_empty() {
            0
        } else {
            SESSION_TTL.as_secs()
        };
        let cookie =
            format!("{COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={age}{secure}");
        ([(header::SET_COOKIE, cookie)], Json(body)).into_response()
    }

    pub(crate) fn session_response(&self, body: serde_json::Value) -> Response {
        if !self.enabled() {
            return self.cookie_response("", body);
        }
        match self.create_session() {
            Ok(token) => self.cookie_response(&token, body),
            Err(error) => {
                tracing::error!("Could not create login session: {error}");
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            }
        }
    }
}

fn extract_token(headers: &HeaderMap) -> Option<&str> {
    if let Some(value) = headers.get(header::AUTHORIZATION) {
        let (scheme, token) = value.to_str().ok()?.split_once(' ')?;
        return scheme.eq_ignore_ascii_case("bearer").then(|| token.trim());
    }
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .find_map(|part| {
            let (name, token) = part.trim().split_once('=')?;
            (name == COOKIE_NAME && !token.is_empty()).then_some(token)
        })
}

#[derive(Serialize)]
pub struct AuthStatusResponse {
    enabled: bool,
    authenticated: bool,
}

#[derive(Deserialize)]
pub struct LoginRequest {
    password: String,
}

pub async fn auth_status(
    State(auth): State<Arc<AuthManager>>,
    headers: HeaderMap,
) -> Json<AuthStatusResponse> {
    Json(AuthStatusResponse {
        enabled: auth.enabled(),
        authenticated: auth.authorize(&headers).is_some(),
    })
}

pub async fn auth_login(
    State(auth): State<Arc<AuthManager>>,
    axum::Extension(peer): axum::Extension<SocketAddr>,
    Json(body): Json<LoginRequest>,
) -> Response {
    if !auth.enabled() {
        return Json(serde_json::json!({ "ok": true })).into_response();
    }
    if !auth.allow_attempt(peer.ip(), Instant::now()) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": "Too many attempts. Try again in one minute." })),
        )
            .into_response();
    }
    let spec = auth.password_spec.clone();
    match password_job(move || verify_password(&spec, &body.password)).await {
        Ok(true) => {
            auth.attempts.lock().unwrap().remove(&peer.ip());
            auth.session_response(serde_json::json!({ "ok": true }))
        }
        Ok(false) => (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "Invalid password" })),
        )
            .into_response(),
        Err(status) => (
            status,
            Json(serde_json::json!({ "error": "Login unavailable; try again shortly" })),
        )
            .into_response(),
    }
}

pub async fn auth_logout(State(auth): State<Arc<AuthManager>>, headers: HeaderMap) -> Response {
    if let Some(token) = extract_token(&headers) {
        auth.sessions.lock().unwrap().remove(token);
    }
    auth.cookie_response("", serde_json::json!({ "ok": true }))
}

pub(crate) fn browser_hosts(extra: &str) -> Vec<String> {
    let hostname = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    extra
        .split(',')
        .map(str::trim)
        .chain([hostname.trim(), "localhost"])
        .filter(|host| !host.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(crate) fn check_origin(
    req: &Request,
    auth: &AuthManager,
    hosts: &[String],
) -> Result<(), &'static str> {
    let headers = req.headers();
    let host = req
        .uri()
        .authority()
        .map(|a| a.as_str())
        .or_else(|| headers.get(header::HOST)?.to_str().ok())
        .ok_or("Missing Host")?;
    let authority = host
        .parse::<axum::http::uri::Authority>()
        .map_err(|_| "Invalid Host")?;
    let name = authority.host().trim_matches(['[', ']']);
    if !auth.enabled()
        && name.parse::<std::net::IpAddr>().is_err()
        && !hosts
            .iter()
            .any(|allowed| name.eq_ignore_ascii_case(allowed))
    {
        return Err("Use the server IP or configure PORTAL_HOSTS.");
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    if let Some(value) = origins.next() {
        let scheme = if auth.tls_active { "https" } else { "http" };
        let origin = value.to_str().ok().and_then(|v| v.parse::<Uri>().ok());
        if origins.next().is_some()
            || !origin.is_some_and(|origin| {
                origin.scheme_str() == Some(scheme)
                    && origin.authority().is_some_and(|a| a == &authority)
                    && origin.path() == "/"
                    && origin.query().is_none()
            })
        {
            return Err("Invalid Origin");
        }
    }
    Ok(())
}

pub(crate) async fn no_store_api(req: Request, next: Next) -> Response {
    let api = req.uri().path().starts_with("/api/");
    let mut response = next.run(req).await;
    if api {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    response
}

pub async fn require_auth(
    State(auth): State<Arc<AuthManager>>,
    mut req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    if matches!(
        path,
        "/" | "/favicon.svg"
            | "/player.js"
            | "/style.css"
            | "/m3e-tokens.css"
            | "/gsflex-regular.ttf"
            | "/gsflex-semibold.ttf"
            | "/ui-version"
            | "/api/auth/login"
            | "/api/auth/logout"
            | "/api/auth/status"
    ) {
        return next.run(req).await;
    }
    if let Some(grant) = auth.authorize(req.headers()) {
        req.extensions_mut().insert(grant);
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Authentication required" })),
        )
            .into_response()
    }
}

pub(crate) fn tls_acceptor(cert_path: &str, key_path: &str) -> Result<Option<TlsAcceptor>> {
    match (cert_path.is_empty(), key_path.is_empty()) {
        (true, true) => return Ok(None),
        (false, false) => {}
        _ => bail!("Configure both TLS_CERT and TLS_KEY"),
    }
    let cert_file = fs::File::open(cert_path)
        .with_context(|| format!("Failed to open TLS certificate '{cert_path}'"))?;
    let mut cert_reader = BufReader::new(cert_file);
    let certs: Vec<_> = rustls_pemfile::certs(&mut cert_reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("Failed to parse TLS certificates from '{cert_path}'"))?;
    if certs.is_empty() {
        bail!("No certificates found in '{cert_path}'");
    }
    let key_file = fs::File::open(key_path)
        .with_context(|| format!("Failed to open TLS private key '{key_path}'"))?;
    let key = rustls_pemfile::private_key(&mut BufReader::new(key_file))
        .with_context(|| format!("Failed to parse TLS private key '{key_path}'"))?
        .ok_or_else(|| anyhow!("No private key found in '{key_path}'"))?;
    let server_cfg = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("TLS certificate and private key mismatch")?;
    Ok(Some(TlsAcceptor::from(Arc::new(server_cfg))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.append(header::COOKIE, "unrelated=1".parse().unwrap());
        headers.append(
            header::COOKIE,
            format!("rustx_session={token}").parse().unwrap(),
        );
        headers
    }

    #[test]
    fn password_formats_preserve_exact_input() {
        assert_eq!(password_spec("").unwrap(), "");
        assert!(verify_password(
            "sha256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
            "abc"
        ));
        assert!(verify_password(" raw ", " raw "));
        assert!(!verify_password(" raw ", "raw"));
        let spec = password_spec(" λ ").unwrap();
        assert_ne!(spec, password_spec(" λ ").unwrap());
        assert!(verify_password(&spec, " λ "));
        assert!(!verify_password(&spec, "λ"));
        for invalid in ["sha256:", "pbkdf2-sha256:", "pbkdf2-sha256:0:salt:bad"] {
            assert!(!verify_password(invalid, invalid));
        }
    }

    #[test]
    fn login_budget_is_per_peer_and_expires() {
        let auth = AuthManager::new("test", false);
        let now = Instant::now();
        let peer = [127, 0, 0, 1].into();
        for _ in 0..10 {
            assert!(auth.allow_attempt(peer, now));
        }
        assert!(!auth.allow_attempt(peer, now));
        assert!(auth.allow_attempt([127, 0, 0, 2].into(), now));
        assert!(auth.allow_attempt(peer, now + Duration::from_secs(60)));
    }

    #[tokio::test]
    async fn logout_revokes_only_its_own_connections() {
        let auth = Arc::new(AuthManager::new("test", true));
        let response = auth.session_response(serde_json::json!({}));
        let value = response.headers()[header::SET_COOKIE].to_str().unwrap();
        for attr in ["HttpOnly", "Secure", "SameSite=Lax", "Max-Age=86400"] {
            assert!(value.contains(attr));
        }
        let token = value.split(';').next().unwrap().split_once('=').unwrap().1;
        let headers = cookie(token);
        let first = auth.authorize(&headers).unwrap();
        let second = auth
            .authorize(&cookie(&auth.create_session().unwrap()))
            .unwrap();
        let mut bearer = HeaderMap::new();
        bearer.insert(
            header::AUTHORIZATION,
            format!("bEaReR {token}").parse().unwrap(),
        );
        assert!(auth.authorize(&bearer).is_some());
        let logout = auth_logout(State(auth.clone()), headers).await;
        assert!(logout.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0"));
        assert!(!first.valid());
        tokio::time::timeout(Duration::from_secs(1), first.revoked())
            .await
            .unwrap();
        assert!(auth.authorize(&bearer).is_none());
        assert!(second.valid());
        auth.revoke_all();
        assert!(!second.valid());
    }

    #[test]
    fn expiry_is_absolute_and_sessions_are_bounded() {
        let auth = AuthManager::new("test", false);
        let token = auth.create_session().unwrap();
        let expires = auth.sessions.lock().unwrap()[&token].expires;
        assert_eq!(
            auth.authorize(&cookie(&token)).unwrap().expires,
            Some(expires)
        );
        auth.sessions
            .lock()
            .unwrap()
            .get_mut(&token)
            .unwrap()
            .expires = Instant::now();
        assert!(auth.authorize(&cookie(&token)).is_none());
        for _ in 0..=MAX_SESSIONS {
            auth.create_session().unwrap();
        }
        assert_eq!(auth.sessions.lock().unwrap().len(), MAX_SESSIONS);
    }

    #[tokio::test]
    async fn enabling_auth_revokes_passwordless_grants() {
        let auth = AuthManager::new("", false);
        let grant = auth.authorize(&HeaderMap::new()).unwrap();
        auth.revoke_all();
        assert!(!grant.valid());
        tokio::time::timeout(Duration::from_secs(1), grant.revoked())
            .await
            .unwrap();
    }

    #[test]
    fn origins_cover_http_websockets_and_passwordless_hosts() {
        let check = |host: &str, origin: &str, password: &str| {
            let req = axum::http::Request::builder()
                .uri("/ws")
                .header(header::HOST, host)
                .header(header::ORIGIN, origin)
                .body(axum::body::Body::empty())
                .unwrap();
            check_origin(
                &req,
                &AuthManager::new(password, false),
                &["desk.test".into()],
            )
            .is_ok()
        };
        assert!(check("desk.test:8080", "http://desk.test:8080", ""));
        assert!(check("[::1]:8080", "http://[::1]:8080", ""));
        assert!(!check("example.org", "http://example.org", ""));
        for origin in [
            "http://desk.test:8081",
            "https://desk.test:8080",
            "null",
            "http://elsewhere.test",
        ] {
            assert!(!check("desk.test:8080", origin, "pw"));
        }
        assert!(tls_acceptor("", "").unwrap().is_none());
        assert!(tls_acceptor("", "key").is_err());
        assert!(tls_acceptor("cert", "").is_err());
    }
}
