//! All WebRTC viewers share one UDP socket and one task (str0m is sans-IO).
//! Each viewer receives the camera's packets as they are, at the camera's own
//! timestamps, starting at the next keyframe.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::change::SdpOffer;
use str0m::format::Codec as RtcCodec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc};
use tracing::{debug, info, warn};

use crate::config::Config;
use crate::media::{Codec, Frame, Quality, Source};
use crate::playback::{self, Range};

/// What a viewer watches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    Live(Quality),
    Playback { start: u64, end: u64, speed: u32 },
}

impl Feed {
    /// Recordings are always the main stream (HEVC).
    const fn hevc(self) -> bool {
        matches!(self, Self::Live(Quality::Hd) | Self::Playback { .. })
    }
}

#[derive(Debug)]
pub struct NewPeer {
    rtc: Box<Rtc>,
    feed: Feed,
}

/// Handle used by HTTP handlers to admit viewers.
#[derive(Debug, Clone)]
pub struct Signaling {
    tx: mpsc::Sender<NewPeer>,
    local: SocketAddr,
}

#[derive(Debug, thiserror::Error)]
pub enum SignalError {
    #[error("bad offer: {0}")]
    Offer(String),
    #[error("webrtc loop stopped")]
    Closed,
}

impl Signaling {
    /// Accepts a browser's complete (non-trickle) offer and returns the answer.
    pub async fn answer(&self, offer_sdp: &str, feed: Feed) -> Result<String, SignalError> {
        let offer =
            SdpOffer::from_sdp_string(offer_sdp).map_err(|e| SignalError::Offer(e.to_string()))?;
        let mut rtc = Box::new(
            Rtc::builder()
                .clear_codecs()
                .enable_h264(true)
                .enable_h265(true)
                .enable_pcma(true, false)
                .set_ice_lite(true)
                .build(Instant::now()),
        );
        let cand =
            Candidate::host(self.local, "udp").map_err(|e| SignalError::Offer(e.to_string()))?;
        rtc.add_local_candidate(cand);
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|e| SignalError::Offer(e.to_string()))?;
        self.tx
            .send(NewPeer { rtc, feed })
            .await
            .map_err(|_closed| SignalError::Closed)?;
        Ok(answer.to_sdp_string())
    }
}

#[derive(Debug)]
struct Peer {
    id: u64,
    rtc: Box<Rtc>,
    feed: Feed,
    /// Playback download task; aborted when the viewer goes.
    task: Option<tokio::task::JoinHandle<()>>,
    /// Where this viewer's microphone frames go (push-to-talk).
    talk: mpsc::Sender<Arc<[u8]>>,
    video: Option<(Mid, Pt)>,
    audio: Option<(Mid, Pt)>,
    waiting_key: bool,
    connected: bool,
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

impl Peer {
    fn pick(&mut self, mid: Mid, kind: MediaKind) {
        let want = match kind {
            MediaKind::Video if self.feed.hevc() => RtcCodec::H265,
            MediaKind::Video => RtcCodec::H264,
            MediaKind::Audio => RtcCodec::PCMA,
        };
        let pt = self.rtc.writer(mid).and_then(|w| {
            w.payload_params()
                .find(|p| p.spec().codec == want)
                .map(str0m::format::PayloadParams::pt)
        });
        let Some(pt) = pt else {
            warn!(?want, "browser did not offer the camera's codec");
            return;
        };
        match kind {
            MediaKind::Video => self.video = Some((mid, pt)),
            MediaKind::Audio => self.audio = Some((mid, pt)),
        }
    }

    fn write(&mut self, f: &Frame) {
        // Frames written before DTLS is up are lost: keep waiting for a
        // keyframe until the peer can actually receive one.
        if !self.connected {
            return;
        }
        let video = matches!(f.codec, Codec::H264 | Codec::H265);
        let (slot, clock) = match f.codec {
            Codec::H264 | Codec::H265 => {
                if self.waiting_key && !f.keyframe {
                    return;
                }
                (self.video, Frequency::NINETY_KHZ)
            }
            Codec::Pcma if !self.waiting_key => (
                self.audio,
                Frequency::new(8000).unwrap_or(Frequency::NINETY_KHZ),
            ),
            Codec::Pcma => return,
        };
        let Some((mid, pt)) = slot else { return };
        if let Some(w) = self.rtc.writer(mid) {
            let t = MediaTime::new(f.rtp_time, clock);
            match w.write(pt, Instant::now(), t, Arc::clone(&f.data)) {
                Ok(()) if video => self.waiting_key = false,
                Ok(()) => {}
                Err(e) => debug!(error = %e, "write failed"),
            }
        }
    }

    /// Runs str0m until it wants to wait; returns when it next needs a tick.
    async fn drive(&mut self, socket: &UdpSocket) -> Instant {
        loop {
            if !self.rtc.is_alive() {
                return Instant::now();
            }
            match self.rtc.poll_output() {
                Ok(Output::Timeout(t)) => return t,
                Ok(Output::Transmit(t)) => {
                    if let Err(e) = socket.send_to(&t.contents, t.destination).await {
                        debug!(error = %e, "udp send failed");
                    }
                }
                Ok(Output::Event(e)) => self.event(e),
                Err(e) => {
                    warn!(error = %e, "peer failed");
                    self.rtc.disconnect();
                }
            }
        }
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "str0m has many events we ignore"
    )]
    fn event(&mut self, e: Event) {
        match e {
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                self.rtc.disconnect();
            }
            Event::MediaAdded(m) => self.pick(m.mid, m.kind),
            // The browser only sends audio while push-to-talk is held.
            Event::MediaData(d) if Some(d.mid) == self.audio.map(|(m, _)| m) => {
                let _ = self.talk.try_send(Arc::clone(&d.data));
            }
            Event::Connected => {
                self.connected = true;
                info!(feed = ?self.feed, "viewer connected");
            }
            _ => {}
        }
    }
}

async fn recv(
    rx: &mut Option<broadcast::Receiver<Arc<Frame>>>,
) -> Result<Arc<Frame>, broadcast::error::RecvError> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// Binds the shared socket and spawns the loop.
pub async fn start(cfg: Arc<Config>) -> std::io::Result<Signaling> {
    let local = SocketAddr::new(cfg.ice_ip()?, cfg.udp_port);
    let socket = UdpSocket::bind(local).await?;
    info!(%local, "WebRTC socket bound");
    let (tx, rx) = mpsc::channel(8);
    tokio::spawn(run(socket, local, rx, cfg));
    Ok(Signaling { tx, local })
}

type FrameRx = Option<broadcast::Receiver<Arc<Frame>>>;

struct Hub {
    socket: UdpSocket,
    local: SocketAddr,
    cfg: Arc<Config>,
    sources: HashMap<Quality, Arc<Source>>,
    peers: Vec<Peer>,
    sd: FrameRx,
    hd: FrameRx,
    next_id: u64,
    playback_tx: mpsc::Sender<(u64, Arc<Frame>)>,
    talk: mpsc::Sender<Arc<[u8]>>,
}

impl Hub {
    /// Drives every peer; returns the earliest time one needs a tick.
    async fn drive(&mut self) -> Instant {
        let mut deadline = Instant::now() + Duration::from_millis(100);
        for p in &mut self.peers {
            deadline = deadline.min(p.drive(&self.socket).await);
        }
        let before = self.peers.len();
        self.peers.retain(|p| p.rtc.is_alive());
        if self.peers.len() != before {
            info!(viewers = self.peers.len(), "viewer left");
        }
        deadline
    }

    /// Holds a source subscription only while someone watches that quality.
    async fn sync_sources(&mut self) {
        for q in [Quality::Sd, Quality::Hd] {
            let wanted = self.peers.iter().any(|p| p.feed == Feed::Live(q));
            let rx = if q == Quality::Sd {
                &mut self.sd
            } else {
                &mut self.hd
            };
            if !wanted {
                *rx = None;
            } else if rx.is_none()
                && let Some(src) = self.sources.get(&q)
            {
                *rx = Some(src.subscribe(&self.cfg).await);
            }
        }
    }

    fn admit(&mut self, np: NewPeer) {
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        info!(viewers = self.peers.len().saturating_add(1), feed = ?np.feed, "viewer joined");
        let task = match np.feed {
            Feed::Playback { start, end, speed } => {
                let (cfg, out) = (Arc::clone(&self.cfg), self.playback_tx.clone());
                let (tx, mut rx) = mpsc::channel(64);
                Some(tokio::spawn(async move {
                    let forward = async move {
                        while let Some(f) = rx.recv().await {
                            if out.send((id, f)).await.is_err() {
                                break;
                            }
                        }
                    };
                    tokio::join!(playback::run(cfg, Range { start, end, speed }, tx), forward);
                }))
            }
            Feed::Live(_) => None,
        };
        self.peers.push(Peer {
            id,
            rtc: np.rtc,
            feed: np.feed,
            task,
            talk: self.talk.clone(),
            video: None,
            audio: None,
            waiting_key: true,
            connected: false,
        });
    }

    fn playback_frame(&mut self, id: u64, f: &Frame) {
        if let Some(p) = self.peers.iter_mut().find(|p| p.id == id) {
            p.write(f);
        }
    }

    fn udp(&mut self, buf: &[u8], source: SocketAddr) {
        let Ok(contents) = buf.try_into() else { return };
        let input = Input::Receive(
            Instant::now(),
            Receive {
                proto: Protocol::Udp,
                source,
                destination: self.local,
                contents,
            },
        );
        if let Some(p) = self.peers.iter_mut().find(|p| p.rtc.accepts(&input))
            && let Err(e) = p.rtc.handle_input(input)
        {
            warn!(error = %e, "peer input failed");
            p.rtc.disconnect();
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        for p in &mut self.peers {
            if p.rtc.is_alive() && p.rtc.handle_input(Input::Timeout(now)).is_err() {
                p.rtc.disconnect();
            }
        }
    }
}

async fn run(
    socket: UdpSocket,
    local: SocketAddr,
    mut new_peers: mpsc::Receiver<NewPeer>,
    cfg: Arc<Config>,
) {
    let sources = [Quality::Sd, Quality::Hd]
        .into_iter()
        .map(|q| (q, Source::new(q)))
        .collect();
    let (playback_tx, mut playback_rx) = mpsc::channel(256);
    let cfg_for_talk = Arc::clone(&cfg);
    let mut hub = Hub {
        socket,
        local,
        cfg,
        sources,
        peers: Vec::new(),
        sd: None,
        hd: None,
        next_id: 0,
        playback_tx,
        talk: crate::talk::start(Arc::clone(&cfg_for_talk)),
    };

    let mut buf = vec![0_u8; 2000];
    loop {
        let deadline = hub.drive().await;
        hub.sync_sources().await;
        tokio::select! {
            Some(np) = new_peers.recv() => hub.admit(np),
            r = hub.socket.recv_from(&mut buf) => match r {
                Ok((n, source)) => hub.udp(buf.get(..n).unwrap_or_default(), source),
                Err(e) => warn!(error = %e, "udp recv failed"),
            },
            f = recv(&mut hub.sd) => forward(&mut hub.peers, Quality::Sd, f),
            f = recv(&mut hub.hd) => forward(&mut hub.peers, Quality::Hd, f),
            Some((id, f)) = playback_rx.recv() => hub.playback_frame(id, &f),
            () = tokio::time::sleep_until(deadline.into()) => {}
        }
        hub.tick();
    }
}

fn forward(peers: &mut [Peer], q: Quality, f: Result<Arc<Frame>, broadcast::error::RecvError>) {
    let viewers = peers.iter_mut().filter(|p| p.feed == Feed::Live(q));
    match f {
        Ok(frame) => viewers.for_each(|p| p.write(&frame)),
        // Fell behind: drop to the next keyframe rather than show corruption.
        Err(broadcast::error::RecvError::Lagged(n)) => {
            warn!(?q, skipped = n, "viewer loop lagged");
            viewers.for_each(|p| p.waiting_key = true);
        }
        Err(broadcast::error::RecvError::Closed) => {}
    }
}
