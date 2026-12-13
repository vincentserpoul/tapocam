//! Optional OIDC login (Authelia): authorization code + PKCE, then an opaque
//! session cookie. Disabled when no issuer is configured (local dev).
//!
//! The ID token comes straight from the token endpoint over TLS, so its
//! claims are checked (iss, aud, exp, nonce) without verifying the JWS
//! signature, as OIDC Core 3.1.3.7 allows for this flow.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio::sync::Mutex;
use tracing::{info, warn};

const COOKIE: &str = "tapocam_session";
const SESSION_DAYS: u64 = 30;
const LOGIN_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub public_url: String,
}

#[derive(Debug, Deserialize)]
struct Discovery {
    authorization_endpoint: String,
    token_endpoint: String,
}

#[derive(Debug)]
struct Pending {
    verifier: String,
    nonce: String,
    created: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Session {
    user: String,
    expires: u64,
}

#[derive(Debug)]
pub struct Auth {
    cfg: OidcConfig,
    http: reqwest::Client,
    discovery: Mutex<Option<Arc<Discovery>>>,
    pending: Mutex<HashMap<String, Pending>>,
    /// sha256(token) -> session; persisted so restarts keep people signed in.
    sessions: Mutex<HashMap<String, Session>>,
    file: PathBuf,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn random_token() -> String {
    B64URL.encode(rand::rng().random::<[u8; 32]>())
}

fn hash(token: &str) -> String {
    hex_lower(&Sha256::digest(token.as_bytes()))
}

fn hex_lower(b: &[u8]) -> String {
    use std::fmt::Write as _;
    b.iter().fold(
        String::with_capacity(b.len().saturating_mul(2)),
        |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        },
    )
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

/// Claims we check in the ID token.
#[derive(Debug, Deserialize)]
struct Claims {
    iss: String,
    aud: serde_json::Value,
    exp: u64,
    nonce: Option<String>,
    sub: String,
    preferred_username: Option<String>,
}

fn id_token_claims(jwt: &str) -> Option<Claims> {
    let payload = jwt.split('.').nth(1)?;
    serde_json::from_slice(&B64URL.decode(payload).ok()?).ok()
}

impl Auth {
    pub async fn new(cfg: OidcConfig, data_dir: &str) -> Arc<Self> {
        let file = PathBuf::from(data_dir).join("sessions.json");
        let now = unix_now();
        let sessions: HashMap<String, Session> = tokio::fs::read(&file)
            .await
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let sessions = sessions
            .into_iter()
            .filter(|(_, s)| s.expires > now)
            .collect();
        Arc::new(Self {
            cfg,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap_or_default(),
            discovery: Mutex::default(),
            pending: Mutex::default(),
            sessions: Mutex::new(sessions),
            file,
        })
    }

    fn redirect_uri(&self) -> String {
        format!(
            "{}/auth/callback",
            self.cfg.public_url.trim_end_matches('/')
        )
    }

    async fn discovery(&self) -> Result<Arc<Discovery>, String> {
        let mut d = self.discovery.lock().await;
        if let Some(d) = d.as_ref() {
            return Ok(Arc::clone(d));
        }
        let url = format!(
            "{}/.well-known/openid-configuration",
            self.cfg.issuer.trim_end_matches('/')
        );
        let got: Discovery = self
            .http
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        let got = Arc::new(got);
        *d = Some(Arc::clone(&got));
        Ok(got)
    }

    async fn user(&self, headers: &HeaderMap) -> Option<String> {
        let token = cookie_value(headers, COOKIE)?;
        let sessions = self.sessions.lock().await;
        sessions
            .get(&hash(token))
            .filter(|s| s.expires > unix_now())
            .map(|s| s.user.clone())
    }

    async fn persist(&self) {
        let data = serde_json::to_vec(&*self.sessions.lock().await).unwrap_or_default();
        if let Err(e) = tokio::fs::write(&self.file, data).await {
            warn!(error = %e, "could not save sessions");
        }
    }
}

/// Lets through `/auth/*`, health and install assets; everything else needs a session.
pub async fn guard(State(auth): State<Option<Arc<Auth>>>, req: Request, next: Next) -> Response {
    let Some(auth) = auth else {
        return next.run(req).await;
    };
    let path = req.uri().path();
    let open = path.starts_with("/auth/")
        || path == "/api/health"
        || path == "/manifest.webmanifest"
        || path == "/sw.js"
        // Manifest icons are fetched without cookies.
        || ((path.starts_with("/icon") || path == "/apple-touch-icon.png")
            && path.rfind('/') == Some(0));
    if open || auth.user(req.headers()).await.is_some() {
        return next.run(req).await;
    }
    if path.starts_with("/api/") {
        StatusCode::UNAUTHORIZED.into_response()
    } else {
        Redirect::to("/auth/login").into_response()
    }
}

pub async fn login(State(auth): State<Option<Arc<Auth>>>) -> Response {
    let Some(auth) = auth else {
        return Redirect::to("/").into_response();
    };
    let d = match auth.discovery().await {
        Ok(d) => d,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                format!("OIDC discovery failed: {e}"),
            )
                .into_response();
        }
    };
    let (state, verifier, nonce) = (random_token(), random_token(), random_token());
    let challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
    let mut p = auth.pending.lock().await;
    p.retain(|_, v| v.created.elapsed() < LOGIN_TTL);
    p.insert(
        state.clone(),
        Pending {
            verifier,
            nonce: nonce.clone(),
            created: Instant::now(),
        },
    );
    drop(p);
    let mut url = match url::Url::parse(&d.authorization_endpoint) {
        Ok(u) => u,
        Err(e) => return (StatusCode::BAD_GATEWAY, e.to_string()).into_response(),
    };
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &auth.cfg.client_id)
        .append_pair("redirect_uri", &auth.redirect_uri())
        .append_pair("scope", "openid profile")
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    Redirect::to(url.as_str()).into_response()
}

#[derive(Debug, Deserialize)]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    id_token: String,
}

pub async fn callback(
    State(auth): State<Option<Arc<Auth>>>,
    Query(q): Query<Callback>,
) -> Response {
    let Some(auth) = auth else {
        return Redirect::to("/").into_response();
    };
    match finish(&auth, q).await {
        Ok(cookie) => ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response(),
        Err(e) => {
            warn!(error = %e, "login failed");
            (
                StatusCode::FORBIDDEN,
                format!("Login failed: {e}. Try again: /auth/login"),
            )
                .into_response()
        }
    }
}

async fn finish(auth: &Auth, q: Callback) -> Result<String, String> {
    if let Some(e) = q.error {
        return Err(e);
    }
    let (code, state) = q.code.zip(q.state).ok_or("missing code")?;
    let pending = auth
        .pending
        .lock()
        .await
        .remove(&state)
        .ok_or("unknown or expired login")?;
    if pending.created.elapsed() > LOGIN_TTL {
        return Err("login took too long".into());
    }
    let d = auth.discovery().await?;
    let tokens: TokenResponse = auth
        .http
        .post(&d.token_endpoint)
        .basic_auth(&auth.cfg.client_id, Some(&auth.cfg.client_secret))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", auth.redirect_uri().as_str()),
            ("code_verifier", pending.verifier.as_str()),
        ])
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let c = id_token_claims(&tokens.id_token).ok_or("unreadable id_token")?;
    let id = auth.cfg.client_id.as_str();
    let aud_ok = c.aud.as_str() == Some(id)
        || c.aud
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(id)));
    if c.iss.trim_end_matches('/') != auth.cfg.issuer.trim_end_matches('/') || !aud_ok {
        return Err("id_token issuer or audience mismatch".into());
    }
    if c.exp <= unix_now() || c.nonce.as_deref() != Some(pending.nonce.as_str()) {
        return Err("id_token expired or nonce mismatch".into());
    }
    let user = c.preferred_username.unwrap_or(c.sub);
    let token = random_token();
    let expires = unix_now().saturating_add(SESSION_DAYS * 86_400);
    auth.sessions.lock().await.insert(
        hash(&token),
        Session {
            user: user.clone(),
            expires,
        },
    );
    auth.persist().await;
    info!(%user, "signed in");
    Ok(format!(
        "{COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={}",
        SESSION_DAYS * 86_400
    ))
}

pub async fn logout(State(auth): State<Option<Arc<Auth>>>, headers: HeaderMap) -> Response {
    if let (Some(auth), Some(token)) = (auth, cookie_value(&headers, COOKIE)) {
        auth.sessions.lock().await.remove(&hash(token));
        auth.persist().await;
    }
    let clear = format!("{COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=0");
    ([(header::SET_COOKIE, clear)], "Signed out").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cookie_and_claims() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            "a=1; tapocam_session=abc; b=2".parse().unwrap(),
        );
        assert_eq!(cookie_value(&h, COOKIE), Some("abc"));
        let payload =
            B64URL.encode(br#"{"iss":"https://id","aud":"tapocam","exp":9,"nonce":"n","sub":"u"}"#);
        let c = id_token_claims(&format!("h.{payload}.s")).unwrap();
        assert_eq!(
            (c.iss.as_str(), c.sub.as_str(), c.exp),
            ("https://id", "u", 9)
        );
    }
}
