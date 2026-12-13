use std::time::Duration;

use rand::RngExt as _;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::Error;
use crate::crypto::{self, SessionCipher};

/// The control API always logs in as `admin`; the password is the cloud
/// account's (or, with Third-Party Compatibility on, the camera account's).
const ADMIN: &str = "admin";
// An error in the outer (unencrypted) securePassthrough reply means the
// camera refused the session itself, before running the request: expired
// (-40401), keys replaced by another client's login (-40210), and others
// seen in the field (-40421). Method errors come back inside the decrypted
// reply instead. So any outer error is answered with one fresh login.

fn str_at<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}

fn i64_at(v: &Value, ptr: &str) -> Option<i64> {
    v.pointer(ptr).and_then(Value::as_i64)
}

#[derive(Clone)]
pub struct Credentials {
    hashed_pw: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials(..)")
    }
}

impl Credentials {
    pub fn new(password: &str) -> Self {
        Self {
            hashed_pw: crypto::hash_password(password),
        }
    }
}

/// One call inside a `multipleRequest`.
#[derive(Debug, Clone, Serialize)]
pub struct Request {
    pub method: String,
    pub params: Value,
}

impl Request {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug)]
struct Session {
    stok: String,
    seq: i64,
    cnonce: String,
    cipher: SessionCipher,
}

/// A logged-in control channel to one camera. Requests are serialized: the
/// camera checks a strictly increasing sequence number.
#[derive(Debug)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    creds: Credentials,
    session: Mutex<Option<Session>>,
}

impl Client {
    pub fn new(host: &str, creds: Credentials) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            // The camera serves a self-signed certificate.
            .tls_danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self {
            http,
            base: format!("https://{host}"),
            creds,
            session: Mutex::new(None),
        })
    }

    async fn post(
        &self,
        url: &str,
        body: String,
        headers: &[(&str, String)],
    ) -> Result<Value, Error> {
        let mut req = self
            .http
            .post(url)
            .header("Content-Type", "application/json; charset=UTF-8")
            .body(body);
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        Ok(req.send().await?.json().await?)
    }

    async fn login(&self) -> Result<Session, Error> {
        let cnonce = hex::encode_upper(rand::rng().random::<[u8; 8]>());
        let url = format!("{}/", self.base);
        let first = json!({"method":"login","params":{"cnonce":cnonce,"encrypt_type":"3","username":ADMIN}});
        let r = self.post(&url, first.to_string(), &[]).await?;
        let nonce = str_at(&r, "/result/data/nonce")
            .ok_or_else(|| Error::protocol(format!("no nonce in {r}")))?;
        let confirm = str_at(&r, "/result/data/device_confirm").unwrap_or_default();
        if confirm != crypto::device_confirm(&self.creds.hashed_pw, &cnonce, nonce) {
            return Err(Error::BadCredentials);
        }
        let digest = crypto::digest_passwd(&self.creds.hashed_pw, &cnonce, nonce);
        let second = json!({"method":"login","params":{"cnonce":cnonce,"encrypt_type":"3","digest_passwd":digest,"username":ADMIN}});
        let r = self.post(&url, second.to_string(), &[]).await?;
        let (Some(stok), Some(seq)) = (str_at(&r, "/result/stok"), i64_at(&r, "/result/start_seq"))
        else {
            let code = i64_at(&r, "/error_code").unwrap_or_default();
            warn!(code, "camera rejected login");
            return Err(Error::LoginRejected { code });
        };
        info!("logged in to camera");
        Ok(Session {
            stok: stok.to_owned(),
            seq,
            cipher: SessionCipher::derive(&self.creds.hashed_pw, &cnonce, nonce),
            cnonce,
        })
    }

    async fn send(&self, s: &mut Session, inner: &Value) -> Result<Value, Error> {
        let body = json!({"method":"securePassthrough","params":{"request": s.cipher.encrypt_b64(inner.to_string().as_bytes())}})
            .to_string();
        let tag = crypto::request_tag(&self.creds.hashed_pw, &s.cnonce, &body, s.seq);
        let url = format!("{}/stok={}/ds", self.base, s.stok);
        let headers = [("Seq", s.seq.to_string()), ("Tapo_tag", tag)];
        s.seq = s.seq.saturating_add(1);
        let r = self.post(&url, body, &headers).await?;
        match str_at(&r, "/result/response") {
            Some(enc) => Ok(serde_json::from_slice(&s.cipher.decrypt_b64(enc)?)?),
            None => Err(Error::Device {
                method: "securePassthrough".into(),
                code: i64_at(&r, "/error_code").unwrap_or_default(),
            }),
        }
    }

    /// Sends one inner request as is (no `multipleRequest` wrapper) and
    /// returns the decrypted reply. Logs in again once if the camera refuses
    /// the session.
    pub async fn exchange(&self, inner: &Value) -> Result<Value, Error> {
        let mut guard = self.session.lock().await;
        let mut retried = false;
        loop {
            if guard.is_none() {
                *guard = Some(self.login().await?);
            }
            let Some(s) = guard.as_mut() else { continue };
            match self.send(s, inner).await {
                Err(Error::Device { code, .. }) if !retried => {
                    warn!(code, "camera refused the session, logging in again");
                    *guard = None;
                    retried = true;
                }
                other => return other,
            }
        }
    }

    /// Legacy `{"method":"do", ...}` commands (motor moves, manual alarm):
    /// the firmware only accepts them outside `multipleRequest`.
    pub async fn call_do(&self, body: Value) -> Result<Value, Error> {
        let mut inner = json!({"method": "do"});
        if let (Some(dst), Value::Object(src)) = (inner.as_object_mut(), body) {
            dst.extend(src);
        }
        let out = self.exchange(&inner).await?;
        match i64_at(&out, "/error_code") {
            Some(0) | None => Ok(out),
            Some(code) => Err(Error::Device {
                method: "do".into(),
                code,
            }),
        }
    }

    /// Sends several calls in one round-trip. The outer result fails only if
    /// the transport does; each call has its own result.
    pub async fn call_many(&self, reqs: &[Request]) -> Result<Vec<Result<Value, Error>>, Error> {
        let out = self
            .exchange(&json!({"method":"multipleRequest","params":{"requests":reqs}}))
            .await?;
        let responses = out
            .pointer("/result/responses")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::protocol(format!("no responses in {out}")))?;
        Ok(responses
            .iter()
            .map(|r| match i64_at(r, "/error_code") {
                Some(0) => Ok(r.get("result").cloned().unwrap_or(Value::Null)),
                code => Err(Error::Device {
                    method: str_at(r, "/method").unwrap_or_default().to_owned(),
                    code: code.unwrap_or_default(),
                }),
            })
            .collect())
    }

    /// One call; returns its `result` object.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.call_many(&[Request::new(method, params)])
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::protocol("empty response"))?
    }
}
