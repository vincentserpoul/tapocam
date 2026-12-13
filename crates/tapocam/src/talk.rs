//! Push-to-talk: A-law frames from a browser go to the camera speaker over
//! the media port. A session opens on the first frame and closes after a
//! short silence, so the camera is free between presses.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::config::Config;
use crate::tsmux::TsMux;

/// Silence after which the talk session is closed.
const IDLE: Duration = Duration::from_millis(1500);
/// Frames per media part (5 x 20 ms): fewer, larger parts.
const BATCH: usize = 5;

pub fn start(cfg: Arc<Config>) -> mpsc::Sender<Arc<[u8]>> {
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(run(cfg, rx));
    tx
}

async fn run(cfg: Arc<Config>, mut rx: mpsc::Receiver<Arc<[u8]>>) {
    while let Some(first) = rx.recv().await {
        match talk(&cfg, first, &mut rx).await {
            Ok(()) => info!("talk ended"),
            Err(e) => warn!(error = %e, "talk failed"),
        }
        // Drop what queued up while failing, so the next press starts fresh.
        while rx.try_recv().is_ok() {}
    }
}

async fn talk(
    cfg: &Config,
    first: Arc<[u8]>,
    rx: &mut mpsc::Receiver<Arc<[u8]>>,
) -> Result<(), tapo::Error> {
    let mut s = tapo::MediaSession::connect(&cfg.camera, &cfg.password).await?;
    s.request(json!({"talk": {"mode": "half_duplex"}, "method": "get"}))
        .await?;
    let session = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(part) = s.recv().await {
            let j = part?.json().unwrap_or_default();
            if let Some(code) = j
                .pointer("/params/error_code")
                .and_then(serde_json::Value::as_i64)
                && code != 0
            {
                return Err(tapo::Error::Device {
                    method: "talk".into(),
                    code,
                });
            }
            if let Some(id) = j.pointer("/params/session_id") {
                let id = id
                    .as_u64()
                    .or_else(|| id.as_str().and_then(|s| s.parse().ok()));
                return id.ok_or_else(|| tapo::Error::Protocol("bad session id".into()));
            }
        }
        Err(tapo::Error::Protocol("media port closed".into()))
    })
    .await
    .map_err(|_elapsed| tapo::Error::Protocol("no talk session".into()))??;
    info!(session, "talk started");
    let mut mux = TsMux::default();
    let mut buf: Vec<u8> = first.to_vec();
    loop {
        let more = tokio::time::timeout(IDLE, rx.recv()).await.ok().flatten();
        if let Some(f) = &more {
            buf.extend_from_slice(f);
        }
        if buf.len() >= 160 * BATCH || (more.is_none() && !buf.is_empty()) {
            s.send_audio(session, &mux.mux(&buf), false).await?;
            buf.clear();
        }
        if more.is_none() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

    /// G.711 A-law encoder (only needed to synthesise a test tone).
    fn alaw(sample: i16) -> u8 {
        let mut s = i32::from(sample) >> 3;
        let sign = if s >= 0 { 0xd5 } else { 0x55 };
        if s < 0 {
            s = -s - 1;
        }
        let s = s.min(0x0fff);
        let seg = (0..8).find(|&i| s < (0x20 << i)).unwrap_or(7);
        let mant = if seg == 0 { s >> 1 } else { s >> seg } & 0x0f;
        (u8::try_from((seg << 4) | mant).unwrap()) ^ sign
    }

    /// Beeps the camera speaker: `TAPOCAM_TALK_TEST=1 cargo test talk_tone -- --nocapture`.
    #[tokio::test]
    async fn talk_tone() {
        if std::env::var("TAPOCAM_TALK_TEST").is_err() {
            return;
        }
        let cfg = Config::parse_from(["tapocam"]);
        // 1 kHz at 8 kHz sampling is 8 samples per period: an exact table.
        let table: [i16; 8] = [0, 7071, 10000, 7071, 0, -7071, -10000, -7071];
        let frame: Vec<u8> = (0..160).map(|i| alaw(table[i % 8])).collect();
        let (tx, mut rx) = mpsc::channel(256);
        let first: Arc<[u8]> = frame.clone().into();
        tokio::spawn(async move {
            for _ in 0..100 {
                tx.send(Arc::from(frame.as_slice())).await.unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        talk(&cfg, first, &mut rx).await.unwrap();
    }
}
