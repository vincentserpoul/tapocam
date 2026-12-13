use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// Detected offline from the camera's challenge: no login attempt was spent.
    #[error("wrong password (checked against the camera's challenge, no attempt used)")]
    BadCredentials,
    /// The camera refused the login. Never retried automatically: the camera
    /// locks the account after a few failures.
    #[error("login rejected by camera (code {code})")]
    LoginRejected { code: i64 },
    #[error("camera returned error {code} for {method}")]
    Device { method: String, code: i64 },
    #[error("protocol: {0}")]
    Protocol(String),
}

impl Error {
    pub(crate) fn protocol(msg: impl Into<String>) -> Self {
        Self::Protocol(msg.into())
    }
}
