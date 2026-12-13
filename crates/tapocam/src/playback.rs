//! SD-card playback for one viewer: downloads the range over the media port,
//! demuxes the MPEG-TS and paces frames to wall-clock time (times `speed`).
//! The camera sends a download as fast as we read, so pacing here also gives
//! fast-forward without any camera support.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::{info, warn};

use crate::config::Config;
use crate::media::{Codec, Frame};
use crate::tsdemux::{Demuxer, Es};

#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct Range {
    pub start: u64,
    pub end: u64,
    #[serde(default = "one")]
    pub speed: u32,
}

const fn one() -> u32 {
    1
}

/// Download request for an SD range (what the Tapo app sends).
pub fn download_request(start: u64, end: u64) -> serde_json::Value {
    json!({"download": {"client_id": 1, "channels": [0], "media_type": 0,
        "start_time": start.to_string(), "end_time": end.to_string(), "player_id": "tapocam"}, "method": "get"})
}

/// Streams `range` into `tx` until it ends or the viewer goes away.
pub async fn run(cfg: Arc<Config>, range: Range, tx: mpsc::Sender<Arc<Frame>>) {
    match stream(&cfg, range, &tx).await {
        Ok(()) => info!(start = range.start, "playback finished"),
        Err(e) => warn!(error = %e, "playback failed"),
    }
}

struct Pacer {
    speed: u64,
    first_pts: Option<u64>,
    t0: Instant,
}

impl Pacer {
    /// Waits until `pts` is due; returns the RTP time scaled by speed.
    async fn wait(&mut self, pts: u64) -> u64 {
        let first = *self.first_pts.get_or_insert(pts);
        let media = pts.saturating_sub(first) / self.speed.max(1);
        let due = self.t0 + Duration::from_micros(media.saturating_mul(1000) / 90);
        tokio::time::sleep_until(due).await;
        media
    }
}

async fn stream(
    cfg: &Config,
    range: Range,
    tx: &mpsc::Sender<Arc<Frame>>,
) -> Result<(), tapo::Error> {
    let mut s = tapo::MediaSession::connect(&cfg.camera, &cfg.password).await?;
    s.request(download_request(range.start, range.end)).await?;
    let mut demux = Demuxer::default();
    let mut pacer = Pacer {
        speed: u64::from(range.speed),
        first_pts: None,
        t0: Instant::now(),
    };
    let mut started = false;
    while let Some(part) = s.recv().await {
        let part = part?;
        if let Some(j) = part.json() {
            if j.pointer("/params/status").and_then(|v| v.as_str()) == Some("finished") {
                break;
            }
            if let Some(code) = j
                .pointer("/params/error_code")
                .and_then(serde_json::Value::as_i64)
                && code != 0
            {
                return Err(tapo::Error::Device {
                    method: "download".into(),
                    code,
                });
            }
            continue;
        }
        if let (Some(sess), Some(seq)) = (part.session, part.seq) {
            s.ack(sess, seq).await?;
        }
        if part.mime != "video/mp2t" {
            continue;
        }
        for es in demux.push(&part.data) {
            if !send(es, &mut pacer, &mut started, range.speed, tx).await {
                return Ok(());
            }
        }
    }
    for es in demux.flush() {
        if !send(es, &mut pacer, &mut started, range.speed, tx).await {
            break;
        }
    }
    Ok(())
}

/// Returns false once the viewer is gone.
async fn send(
    es: Es,
    pacer: &mut Pacer,
    started: &mut bool,
    speed: u32,
    tx: &mpsc::Sender<Arc<Frame>>,
) -> bool {
    let video = matches!(es.codec, Codec::H264 | Codec::H265);
    // Start on a keyframe so the first picture decodes.
    let keyframe = video && is_keyframe(es.codec, &es.data);
    if !*started {
        if !keyframe {
            return !tx.is_closed();
        }
        *started = true;
    }
    // Audio only makes sense at normal speed.
    if !video && speed != 1 {
        return !tx.is_closed();
    }
    let t = pacer.wait(es.pts).await;
    let rtp_time = if video { t } else { t.saturating_mul(8) / 90 };
    tx.send(Arc::new(Frame {
        codec: es.codec,
        rtp_time,
        keyframe,
        data: es.data.into(),
    }))
    .await
    .is_ok()
}

/// True when the access unit contains an IRAP (HEVC) or IDR (H.264) slice.
fn is_keyframe(codec: Codec, annexb: &[u8]) -> bool {
    annexb.windows(4).any(|w| {
        if w.get(..3) != Some(&[0, 0, 1]) {
            return false;
        }
        let h = w.get(3).copied().unwrap_or_default();
        match codec {
            Codec::H265 => (16..=21).contains(&((h >> 1) & 0x3f)),
            Codec::H264 => h & 0x1f == 5,
            Codec::Pcma => false,
        }
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn key(d: &[u8]) -> bool {
        is_keyframe(Codec::H265, d)
    }

    #[test]
    fn keyframes() {
        assert!(is_keyframe(
            Codec::H265,
            &[0, 0, 0, 1, 0x40, 1, 0, 0, 1, 0x26, 1]
        ));
        assert!(!is_keyframe(Codec::H265, &[0, 0, 0, 1, 0x02, 1]));
        assert!(is_keyframe(Codec::H264, &[0, 0, 1, 0x65]));
    }
}
