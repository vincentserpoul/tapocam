//! One RTSP session per quality, started on demand and fanned out to every
//! viewer through a broadcast channel. Packets are never decoded.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt as _;
use retina::client::{
    Credentials, PlayOptions, Session, SessionOptions, SetupOptions, TcpTransportOptions, Transport,
};
use retina::codec::{CodecItem, ParametersRef};
use serde::Deserialize;
use tokio::sync::{Mutex, broadcast};
use tracing::{info, warn};

use crate::annexb;
use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    /// stream2: H.264 1280x720.
    Sd,
    /// stream1: HEVC 3840x2160.
    Hd,
}

impl Quality {
    pub const fn path(self) -> &'static str {
        match self {
            Self::Sd => "stream2",
            Self::Hd => "stream1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
    Pcma,
}

#[derive(Debug)]
pub struct Frame {
    pub codec: Codec,
    /// RTP time in the codec's clock (90 kHz video, 8 kHz audio) since the session started.
    pub rtp_time: u64,
    pub keyframe: bool,
    /// Annex B for video (keyframes carry their parameter sets), raw A-law for audio.
    pub data: Arc<[u8]>,
}

/// A lazily started RTSP pull for one quality.
#[derive(Debug)]
pub struct Source {
    quality: Quality,
    tx: broadcast::Sender<Arc<Frame>>,
    running: Mutex<bool>,
}

/// How long a source stays connected without viewers, so reopening the app
/// (or switching quality back) shows video without a new RTSP handshake.
const IDLE_GRACE: Duration = Duration::from_secs(60);

impl Source {
    pub fn new(quality: Quality) -> Arc<Self> {
        let (tx, _) = broadcast::channel(1024);
        Arc::new(Self {
            quality,
            tx,
            running: Mutex::new(false),
        })
    }

    /// Subscribes, starting the RTSP pull if it is not running.
    pub async fn subscribe(self: &Arc<Self>, cfg: &Arc<Config>) -> broadcast::Receiver<Arc<Frame>> {
        let rx = self.tx.subscribe();
        let mut running = self.running.lock().await;
        if !*running {
            *running = true;
            let (me, cfg) = (Arc::clone(self), Arc::clone(cfg));
            tokio::spawn(async move { me.run(cfg).await });
        }
        rx
    }

    async fn run(self: Arc<Self>, cfg: Arc<Config>) {
        let mut backoff = Duration::from_secs(1);
        loop {
            match self.pull(&cfg).await {
                Ok(()) => {
                    info!(quality = ?self.quality, "no viewers, closing RTSP");
                    break;
                }
                Err(e) => {
                    warn!(quality = ?self.quality, error = %e, "RTSP failed, retrying in {backoff:?}");
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = backoff.saturating_mul(2).min(Duration::from_secs(30));
            if self.tx.receiver_count() == 0 {
                break;
            }
        }
        *self.running.lock().await = false;
    }

    /// True once nobody has watched for [`IDLE_GRACE`].
    fn idle_too_long(&self, since: &mut Option<tokio::time::Instant>) -> bool {
        if self.tx.receiver_count() > 0 {
            *since = None;
            return false;
        }
        since
            .get_or_insert_with(tokio::time::Instant::now)
            .elapsed()
            > IDLE_GRACE
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "tracing macros inflate the score"
    )]
    /// Streams until there have been no viewers for [`IDLE_GRACE`].
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "retina's CodecItem is non-exhaustive"
    )]
    async fn pull(&self, cfg: &Config) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let url = url::Url::parse(&cfg.rtsp_url(self.quality))?;
        let creds = Credentials {
            username: cfg.username.clone(),
            password: cfg.password.clone(),
        };
        let mut session = Session::describe(
            url,
            SessionOptions::default()
                .creds(Some(creds))
                .user_agent("tapocam".to_owned()),
        )
        .await?;
        let streams = session.streams();
        let video = streams
            .iter()
            .position(|s| s.media() == "video")
            .ok_or("no video stream")?;
        let audio = streams
            .iter()
            .position(|s| s.media() == "audio" && s.encoding_name() == "pcma");
        let video_codec = match streams
            .get(video)
            .map(retina::client::Stream::encoding_name)
        {
            Some("h265") => Codec::H265,
            _ => Codec::H264,
        };
        for i in std::iter::once(video).chain(audio) {
            let opts =
                SetupOptions::default().transport(Transport::Tcp(TcpTransportOptions::default()));
            session.setup(i, opts).await?;
        }
        let mut demuxed = session.play(PlayOptions::default()).await?.demuxed()?;
        info!(quality = ?self.quality, ?video_codec, audio = audio.is_some(), "RTSP playing");
        let mut params: Vec<u8> = Vec::new();
        let mut idle_since: Option<tokio::time::Instant> = None;
        loop {
            let item = tokio::time::timeout(Duration::from_secs(10), demuxed.next())
                .await
                .map_err(|_elapsed| "no media for 10 s")?
                .ok_or("RTSP ended")??;
            if self.idle_too_long(&mut idle_since) {
                return Ok(());
            }
            let frame = match item {
                CodecItem::VideoFrame(f) => {
                    if f.has_new_parameters() || params.is_empty() {
                        let stream = demuxed.streams().get(video);
                        if let Some(p) = stream.and_then(|s| parameter_sets(s, video_codec)) {
                            params = p;
                        }
                    }
                    let Some(frame) = video_frame(&f, video_codec, &params) else {
                        warn!("malformed video frame dropped");
                        continue;
                    };
                    frame
                }
                CodecItem::AudioFrame(f) => Frame {
                    codec: Codec::Pcma,
                    rtp_time: u64::try_from(f.timestamp().elapsed()).unwrap_or_default(),
                    keyframe: false,
                    data: f.data().into(),
                },
                _ => continue,
            };
            // Err only means "no receivers right now".
            let _ = self.tx.send(Arc::new(frame));
        }
    }
}

/// The stream's SPS/PPS (and VPS) in Annex B.
fn parameter_sets(stream: &retina::client::Stream, codec: Codec) -> Option<Vec<u8>> {
    let Some(ParametersRef::Video(v)) = stream.parameters() else {
        return None;
    };
    match codec {
        Codec::H265 => annexb::hvcc_params(v.extra_data()),
        Codec::H264 | Codec::Pcma => annexb::avcc_params(v.extra_data()),
    }
}

/// Annex B frame; keyframes get the parameter sets prepended so a viewer can
/// start decoding on any of them.
fn video_frame(f: &retina::codec::VideoFrame, codec: Codec, params: &[u8]) -> Option<Frame> {
    let keyframe = f.is_random_access_point();
    let mut data = Vec::with_capacity(f.data().len().saturating_add(params.len()));
    if keyframe {
        data.extend_from_slice(params);
    }
    annexb::avcc_to_annexb(f.data(), &mut data)?;
    Some(Frame {
        codec,
        rtp_time: u64::try_from(f.timestamp().elapsed()).unwrap_or_default(),
        keyframe,
        data: data.into(),
    })
}
