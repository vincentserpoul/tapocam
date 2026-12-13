//! The camera's media port (:8800): an HTTP request whose body never ends,
//! carrying multipart parts both ways. Used for SD playback, downloads and
//! talk-back. Video parts are AES-128-CBC encrypted, JSON parts are not.
//!
//! Handshake: digest auth (password = upper-hex SHA-256 or MD5 of the cloud
//! password), then a `Key-Exchange` header gives the nonce the AES key and IV
//! are derived from.

use std::collections::HashMap;

use aes::Aes128;
use cbc::cipher::{
    BlockModeDecrypt as _, BlockModeEncrypt as _, KeyIvInit as _, block_padding::Pkcs7,
};
use md5::{Digest as _, Md5};
use rand::RngExt as _;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::{Error, crypto};

const CLIENT_BOUNDARY: &str = "--client-stream-boundary--";
const USER: &str = "admin";
/// Parts per acknowledgement window.
const WINDOW: u64 = 50;

/// One multipart part from the camera, decrypted.
#[derive(Debug)]
pub struct Part {
    pub mime: String,
    pub session: Option<u64>,
    pub seq: Option<u64>,
    pub data: Vec<u8>,
}

impl Part {
    pub fn json(&self) -> Option<Value> {
        (self.mime == "application/json")
            .then(|| serde_json::from_slice(&self.data).ok())
            .flatten()
    }
}

#[derive(Clone)]
struct StreamCipher {
    key: [u8; 16],
    iv: [u8; 16],
}

impl std::fmt::Debug for StreamCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StreamCipher(..)")
    }
}

fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut h = Md5::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn md5_hex(s: &str) -> String {
    hex::encode(md5(&[s.as_bytes()]))
}

impl StreamCipher {
    fn new(nonce: &str, username: &str, hashed_pw: &str) -> Self {
        Self {
            key: md5(&[nonce.as_bytes(), b":", hashed_pw.as_bytes()]),
            iv: md5(&[username.as_bytes(), b":", nonce.as_bytes()]),
        }
    }

    fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>, Error> {
        cbc::Decryptor::<Aes128>::new(&self.key.into(), &self.iv.into())
            .decrypt_padded_vec::<Pkcs7>(data)
            .map_err(|e| Error::Protocol(format!("media decrypt: {e}")))
    }

    fn encrypt(&self, data: &[u8]) -> Vec<u8> {
        cbc::Encryptor::<Aes128>::new(&self.key.into(), &self.iv.into())
            .encrypt_padded_vec::<Pkcs7>(data)
    }
}

/// `k="v",k2=v2` (also space-separated) into a map.
fn parse_params(s: &str) -> HashMap<String, String> {
    s.split([',', ' '])
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().trim_matches('"').to_owned()))
        .collect()
}

fn parse_headers(block: &str) -> HashMap<String, String> {
    block
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect()
}

async fn read_head(
    r: &mut BufReader<OwnedReadHalf>,
) -> Result<(String, HashMap<String, String>), Error> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if r.read_until(b'\n', &mut head).await.map_err(io)? == 0 {
            return Err(Error::protocol("media port closed"));
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let status = text.lines().next().unwrap_or_default().to_owned();
    Ok((status, parse_headers(&text)))
}

#[expect(clippy::needless_pass_by_value, reason = "used as map_err(io)")]
fn io(e: std::io::Error) -> Error {
    Error::Protocol(format!("media io: {e}"))
}

fn request_head(auth: Option<&str>) -> String {
    let mut s = format!(
        "POST /stream HTTP/1.1\r\nContent-Type: multipart/mixed;boundary={CLIENT_BOUNDARY}\r\nConnection: keep-alive\r\nContent-Length: -1\r\n"
    );
    if let Some(a) = auth {
        s.push_str("Authorization: ");
        s.push_str(a);
        s.push_str("\r\n");
    }
    s.push_str("\r\n");
    s
}

/// An open media connection. Parts arrive on [`MediaSession::recv`].
#[derive(Debug)]
pub struct MediaSession {
    writer: OwnedWriteHalf,
    cipher: StreamCipher,
    parts: mpsc::Receiver<Result<Part, Error>>,
}

impl MediaSession {
    /// Connects and authenticates. `password` is the cloud (or camera account) password.
    pub async fn connect(host: &str, password: &str) -> Result<Self, Error> {
        let stream = TcpStream::connect((host, 8800)).await.map_err(io)?;
        stream.set_nodelay(true).map_err(io)?;
        let (r, mut w) = stream.into_split();
        let mut r = BufReader::new(r);
        w.write_all(request_head(None).as_bytes())
            .await
            .map_err(io)?;
        let (status, headers) = read_head(&mut r).await?;
        if !status.contains("401") {
            return Err(Error::Protocol(format!(
                "media: expected 401, got {status}"
            )));
        }
        let challenge = headers
            .get("www-authenticate")
            .ok_or_else(|| Error::protocol("no challenge"))?;
        let ch = parse_params(challenge.split_once(' ').map_or("", |(_, rest)| rest));
        let get = |k: &str| ch.get(k).map_or("", String::as_str);
        let hashed_pw = if get("encrypt_type") == "3" {
            crypto::hash_password(password)
        } else {
            hex::encode_upper(md5(&[password.as_bytes()]))
        };
        let cnonce = hex::encode(rand::rng().random::<[u8; 24]>());
        let ha1 = md5_hex(&format!("{USER}:{}:{hashed_pw}", get("realm")));
        let ha2 = md5_hex("POST:/stream");
        let response = md5_hex(&format!(
            "{ha1}:{}:00000001:{cnonce}:auth:{ha2}",
            get("nonce")
        ));
        let auth = format!(
            r#"Digest username="{USER}",realm="{}",uri="/stream",algorithm=MD5,nonce="{}",nc=00000001,cnonce="{cnonce}",qop=auth,response="{response}",opaque="{}""#,
            get("realm"),
            get("nonce"),
            get("opaque")
        );
        w.write_all(request_head(Some(&auth)).as_bytes())
            .await
            .map_err(io)?;
        let (status, headers) = read_head(&mut r).await?;
        if !status.contains("200") {
            return Err(Error::LoginRejected { code: 401 });
        }
        let kx = parse_params(
            headers
                .get("key-exchange")
                .ok_or_else(|| Error::protocol("no Key-Exchange"))?,
        );
        let nonce = kx
            .get("nonce")
            .ok_or_else(|| Error::protocol("no nonce in Key-Exchange"))?;
        let username = kx.get("username").map_or(USER, String::as_str);
        let cipher = StreamCipher::new(nonce, username, &hashed_pw);
        let boundary = headers
            .get("content-type")
            .and_then(|ct| ct.split_once("boundary="))
            .map_or("--device-stream-boundary--".to_owned(), |(_, b)| {
                b.trim().to_owned()
            });
        let (tx, parts) = mpsc::channel(256);
        tokio::spawn(read_parts(r, boundary, cipher.clone(), tx));
        Ok(Self {
            writer: w,
            cipher,
            parts,
        })
    }

    async fn send_part(&mut self, headers: &[(&str, String)], body: &[u8]) -> Result<(), Error> {
        use std::fmt::Write as _;
        let mut out = format!("--{CLIENT_BOUNDARY}\r\n");
        for (k, v) in headers {
            let _ = write!(out, "{k}: {v}\r\n");
        }
        let _ = write!(out, "Content-Length: {}\r\n\r\n", body.len());
        let mut bytes = out.into_bytes();
        bytes.extend_from_slice(body);
        bytes.extend_from_slice(b"\r\n");
        self.writer.write_all(&bytes).await.map_err(io)
    }

    /// Sends `{"type":"request","seq":…,"params":params}` (plaintext JSON).
    pub async fn request(&mut self, params: Value) -> Result<(), Error> {
        let seq = rand::rng().random_range(1000_u32..0x7fff);
        let body = json!({"type": "request", "seq": seq, "params": params}).to_string();
        self.send_part(
            &[
                ("Content-Type", "application/json".into()),
                ("X-Data-Window-Size", WINDOW.to_string()),
            ],
            body.as_bytes(),
        )
        .await
    }

    /// Acknowledges received parts so the camera keeps sending.
    pub async fn ack(&mut self, session: u64, seq: u64) -> Result<(), Error> {
        if seq == 0 || !seq.is_multiple_of(WINDOW) {
            return Ok(());
        }
        let body = br#"{"type":"notification","params":{"event_type":"stream_sequence"}}"#;
        self.send_part(
            &[
                ("Content-Type", "application/json".into()),
                ("X-Session-Id", session.to_string()),
                ("X-Data-Received", seq.to_string()),
            ],
            body,
        )
        .await
    }

    /// Sends talk-back audio (MPEG-TS with G.711) on a session.
    pub async fn send_audio(
        &mut self,
        session: u64,
        ts: &[u8],
        encrypt: bool,
    ) -> Result<(), Error> {
        let body = if encrypt {
            self.cipher.encrypt(ts)
        } else {
            ts.to_vec()
        };
        self.send_part(
            &[
                ("Content-Type", "audio/mp2t".into()),
                ("X-If-Encrypt", u8::from(encrypt).to_string()),
                ("X-Session-Id", session.to_string()),
            ],
            &body,
        )
        .await
    }

    pub async fn recv(&mut self) -> Option<Result<Part, Error>> {
        self.parts.recv().await
    }
}

async fn read_parts(
    mut r: BufReader<OwnedReadHalf>,
    boundary: String,
    cipher: StreamCipher,
    tx: mpsc::Sender<Result<Part, Error>>,
) {
    let res = async {
        let needle = boundary.as_bytes();
        loop {
            // Skip to the next boundary line.
            let mut line = Vec::new();
            loop {
                line.clear();
                if r.read_until(b'\n', &mut line).await.map_err(io)? == 0 {
                    return Ok::<(), Error>(());
                }
                if line.windows(needle.len()).any(|w| w == needle) {
                    break;
                }
            }
            let (_, h) = read_head(&mut r).await?;
            let len: usize = h
                .get("content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or_default();
            let mut data = vec![0_u8; len];
            r.read_exact(&mut data).await.map_err(io)?;
            if h.get("x-if-encrypt").is_some_and(|v| v == "1") {
                data = cipher.decrypt(&data)?;
            }
            let num = |k: &str| h.get(k).and_then(|v| v.parse().ok());
            let part = Part {
                mime: h.get("content-type").cloned().unwrap_or_default(),
                session: num("x-session-id"),
                seq: num("x-data-sequence"),
                data,
            };
            debug!(mime = %part.mime, len, session = ?part.session, seq = ?part.seq, "media part");
            if tx.send(Ok(part)).await.is_err() {
                return Ok(());
            }
        }
    }
    .await;
    if let Err(e) = res {
        warn!(error = %e, "media port reader stopped");
        let _ = tx.send(Err(e)).await;
    }
}
