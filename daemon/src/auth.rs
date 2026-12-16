use anyhow::{anyhow, Context, Result};
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_rustls::rustls;
use tokio_rustls::TlsAcceptor;

const SESSION_TTL: Duration = Duration::from_secs(24 * 3600);
const COOKIE_NAME: &str = "rustx_session";

static TOKEN_FALLBACK_CTR: AtomicU64 = AtomicU64::new(1);

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Pure-Rust SHA-256 digest (32 bytes) with zero extra C/Rust crypto dependencies.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in msg.chunks_exact(64) {
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K256[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        let added = [a, b, c, d, e, f, g, hh];
        for i in 0..8 {
            h[i] = h[i].wrapping_add(added[i]);
        }
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256_bytes(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn random_token() -> String {
    let mut raw = [0u8; 32];
    if let Ok(mut f) = File::open("/dev/urandom") {
        if f.read_exact(&mut raw).is_ok() {
            return sha256_hex(&raw);
        }
    }
    let ctr = TOKEN_FALLBACK_CTR.fetch_add(1, Ordering::Relaxed);
    let now = Instant::now();
    let seed = format!("{:?}-{}-{}", now, ctr, std::process::id());
    sha256_hex(seed.as_bytes())
}

pub struct AuthManager {
    password_spec: String,
    sessions: Mutex<HashMap<String, Instant>>,
    pub tls_active: bool,
}

impl AuthManager {
    pub fn new(password_spec: &str, tls_active: bool) -> Self {
        Self {
            password_spec: password_spec.trim().to_string(),
            sessions: Mutex::new(HashMap::new()),
            tls_active,
        }
    }

    pub fn enabled(&self) -> bool {
        !self.password_spec.is_empty()
    }

    pub fn verify_password(&self, candidate: &str) -> bool {
        if !self.enabled() {
            return true;
        }
        if let Some(hex_spec) = self.password_spec.strip_prefix("sha256:") {
            let expected = hex_spec.trim().to_ascii_lowercase();
            let got = sha256_hex(candidate.as_bytes());
            return ct_eq(got.as_bytes(), expected.as_bytes());
        }
        let expected = sha256_bytes(self.password_spec.as_bytes());
        let got = sha256_bytes(candidate.as_bytes());
        ct_eq(&got, &expected)
    }

    pub fn create_session(&self) -> String {
        let tok = random_token();
        let mut map = self.sessions.lock().unwrap();
        let now = Instant::now();
        map.retain(|_, ts| now.duration_since(*ts) < SESSION_TTL);
        map.insert(tok.clone(), now);
        tok
    }

    pub fn is_valid_token(&self, tok: &str) -> bool {
        if tok.is_empty() {
            return false;
        }
        let mut map = self.sessions.lock().unwrap();
        let now = Instant::now();
        if map.len() > 64 {
            map.retain(|_, ts| now.duration_since(*ts) < SESSION_TTL);
        }
        if let Some(ts) = map.get_mut(tok) {
            if now.duration_since(*ts) < SESSION_TTL {
                *ts = now;
                return true;
            }
            map.remove(tok);
        }
        false
    }

    pub fn remove_token(&self, tok: &str) {
        let mut map = self.sessions.lock().unwrap();
        map.remove(tok);
    }

    pub fn extract_token(&self, headers: &HeaderMap, uri: &Uri) -> Option<String> {
        if let Some(cookie_hdr) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
            for part in cookie_hdr.split(';') {
                let kv = part.trim();
                if let Some(val) = kv.strip_prefix(COOKIE_NAME).and_then(|s| s.strip_prefix('=')) {
                    let t = val.trim();
                    if !t.is_empty() {
                        return Some(t.to_string());
                    }
                }
            }
        }
        if let Some(auth_hdr) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
            if let Some(tok) = auth_hdr.strip_prefix("Bearer ").or_else(|| auth_hdr.strip_prefix("bearer ")) {
                let t = tok.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
        if let Some(q) = uri.query() {
            for pair in q.split('&') {
                if let Some(val) = pair.strip_prefix("token=") {
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
        None
    }

    pub fn is_request_authenticated(&self, headers: &HeaderMap, uri: &Uri) -> bool {
        if !self.enabled() {
            return true;
        }
        self.extract_token(headers, uri)
            .map(|t| self.is_valid_token(&t))
            .unwrap_or(false)
    }
}

#[derive(Serialize)]
pub struct AuthStatusResponse {
    pub enabled: bool,
    pub authenticated: bool,
}

#[derive(Deserialize)]
pub struct LoginRequest {
    pub password: String,
}

pub async fn auth_status(
    State(auth): State<Arc<AuthManager>>,
    headers: HeaderMap,
    uri: Uri,
) -> Json<AuthStatusResponse> {
    Json(AuthStatusResponse {
        enabled: auth.enabled(),
        authenticated: auth.is_request_authenticated(&headers, &uri),
    })
}

pub async fn auth_login(
    State(auth): State<Arc<AuthManager>>,
    Json(body): Json<LoginRequest>,
) -> Response {
    if !auth.enabled() {
        return Json(serde_json::json!({ "ok": true })).into_response();
    }
    if !auth.verify_password(&body.password) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "ok": false, "error": "Invalid password" })),
        )
            .into_response();
    }
    auth.session_response(serde_json::json!({ "ok": true }))
}

impl AuthManager {
    pub(crate) fn session_response(&self, body: serde_json::Value) -> Response {
        let tok = self.create_session();
        let secure_attr = if self.tls_active { "; Secure" } else { "" };
        let cookie = format!(
            "{}={}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{}",
            COOKIE_NAME,
            tok,
            SESSION_TTL.as_secs(),
            secure_attr
        );
        ([(header::SET_COOKIE, cookie)], Json(body)).into_response()
    }
}

pub async fn auth_logout(
    State(auth): State<Arc<AuthManager>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Some(tok) = auth.extract_token(&headers, &uri) {
        auth.remove_token(&tok);
    }
    let secure_attr = if auth.tls_active { "; Secure" } else { "" };
    let cookie = format!(
        "{}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}",
        COOKIE_NAME, secure_attr
    );
    (
        [(header::SET_COOKIE, cookie)],
        Json(serde_json::json!({ "ok": true })),
    )
        .into_response()
}

pub async fn require_auth(
    State(auth): State<Arc<AuthManager>>,
    req: Request,
    next: Next,
) -> Response {
    if !auth.enabled() {
        return next.run(req).await;
    }
    let path = req.uri().path();
    if path == "/"
        || path == "/favicon.svg"
        || path == "/player.js"
        || path == "/style.css"
        || path == "/m3e-tokens.css"
        || path == "/gsflex-regular.ttf"
        || path == "/gsflex-semibold.ttf"
        || path == "/ui-version"
        || path.starts_with("/api/auth/")
    {
        return next.run(req).await;
    }
    if auth.is_request_authenticated(req.headers(), req.uri()) {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Authentication required" })),
        )
            .into_response()
    }
}

pub fn load_tls_acceptor(cert_path: &str, key_path: &str) -> Result<TlsAcceptor> {
    let cert_file = fs::File::open(cert_path)
        .with_context(|| format!("Failed to open TLS certificate '{}'", cert_path))?;
    let mut cert_reader = BufReader::new(cert_file);
    let certs: Vec<_> = rustls_pemfile::certs(&mut cert_reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("Failed to parse TLS certificates from '{}'", cert_path))?;
    if certs.is_empty() {
        return Err(anyhow!("No certificates found in '{}'", cert_path));
    }

    let key_file = fs::File::open(key_path)
        .with_context(|| format!("Failed to open TLS private key '{}'", key_path))?;
    let mut key_reader = BufReader::new(key_file);
    let key = rustls_pemfile::private_key(&mut key_reader)
        .with_context(|| format!("Failed to parse TLS private key '{}'", key_path))?
        .ok_or_else(|| anyhow!("No private key found in '{}'", key_path))?;

    let server_cfg = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("TLS certificate and private key mismatch")?;

    Ok(TlsAcceptor::from(Arc::new(server_cfg)))
}
