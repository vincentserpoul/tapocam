//! Detection events: ONVIF in, an event log, a live feed for the PWA and ntfy out.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::{Mutex, broadcast};
use tracing::{debug, info, warn};

use crate::config::Config;
use crate::onvif::{self, Notification};

const KEEP: usize = 1000;
/// Minimum gap between two pushes for the same kind.
const NOTIFY_COOLDOWN: Duration = Duration::from_secs(60);
/// Detectors flicker; a re-trigger this soon after an end extends the event.
const MERGE_GAP: u64 = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: u64,
    /// motion, person, pet, vehicle, tamper, linecross, babycry, bark, meow, glass, smart
    pub kind: String,
    /// Unix seconds.
    pub start: u64,
    pub end: Option<u64>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Maps an ONVIF notification to our event kind.
pub fn classify(n: &Notification) -> Option<(String, bool)> {
    let (_, active) = n.state()?;
    let t = n.topic.as_str();
    let kind = if t.contains("CellMotionDetector") {
        "motion".to_owned()
    } else if t.contains("PeopleDetector") {
        "person".to_owned()
    } else if t.contains("TamperDetector") {
        "tamper".to_owned()
    } else if t.contains("LineCross") {
        "linecross".to_owned()
    } else {
        // TPSmartEvent: the rule or item names say what it was.
        let hint = n
            .items
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        [
            ("pet", "pet"),
            ("vehicle", "vehicle"),
            ("cry", "babycry"),
            ("bark", "bark"),
            ("meow", "meow"),
            ("glass", "glass"),
        ]
        .iter()
        .find(|(needle, _)| hint.contains(needle))
        .map_or_else(|| "smart".to_owned(), |(_, k)| (*k).to_owned())
    };
    Some((kind, active))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Started,
    /// Re-triggered within [`MERGE_GAP`] of its end: same event, no new push.
    Resumed,
    Ended,
}

/// Applies a detector edge to the open set and the log.
fn transition(
    open: &mut HashMap<String, u64>,
    log: &mut VecDeque<Event>,
    kind: String,
    active: bool,
    now: u64,
) -> Option<(Event, Change)> {
    if !active {
        let id = open.remove(&kind)?;
        let ev = log.iter_mut().rev().find(|e| e.id == id)?;
        ev.end = Some(now);
        return Some((ev.clone(), Change::Ended));
    }
    if open.contains_key(&kind) {
        return None;
    }
    if let Some(prev) = log.iter_mut().rev().find(|e| e.kind == kind)
        && prev
            .end
            .is_some_and(|end| now.saturating_sub(end) <= MERGE_GAP)
    {
        prev.end = None;
        open.insert(kind, prev.id);
        return Some((prev.clone(), Change::Resumed));
    }
    let id = log.back().map_or(1, |e| e.id.saturating_add(1));
    open.insert(kind.clone(), id);
    let ev = Event {
        id,
        kind,
        start: now,
        end: None,
    };
    log.push_back(ev.clone());
    if log.len() > KEEP {
        log.pop_front();
    }
    Some((ev, Change::Started))
}

#[derive(Debug)]
pub struct Events {
    log: Mutex<VecDeque<Event>>,
    open: Mutex<HashMap<String, u64>>,
    last_push: Mutex<HashMap<String, Instant>>,
    live: broadcast::Sender<Event>,
    file: PathBuf,
    http: reqwest::Client,
    cfg: Arc<Config>,
    notify: HashSet<String>,
    /// Current ONVIF subscription, released on shutdown.
    subscription: Mutex<Option<String>>,
    onvif: Option<onvif::Client>,
}

impl Events {
    pub async fn load(cfg: Arc<Config>) -> std::io::Result<Arc<Self>> {
        tokio::fs::create_dir_all(&cfg.data_dir).await?;
        let file = PathBuf::from(&cfg.data_dir).join("events.jsonl");
        let text = tokio::fs::read_to_string(&file).await.unwrap_or_default();
        // A merged event is persisted again when it ends: keep the last copy.
        let mut by_id: std::collections::BTreeMap<u64, Event> = std::collections::BTreeMap::new();
        for e in text
            .lines()
            .filter_map(|l| serde_json::from_str::<Event>(l).ok())
        {
            by_id.insert(e.id, e);
        }
        let mut log: VecDeque<Event> = by_id.into_values().collect();
        while log.len() > KEEP {
            log.pop_front();
        }
        let (cfg_camera, cfg_user, cfg_pass) = (
            cfg.camera.clone(),
            cfg.username.clone(),
            cfg.password.clone(),
        );
        let notify = cfg
            .notify
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        Ok(Arc::new(Self {
            log: Mutex::new(log),
            open: Mutex::default(),
            last_push: Mutex::default(),
            live: broadcast::channel(64).0,
            file,
            http: reqwest::Client::new(),
            cfg,
            notify,
            subscription: Mutex::default(),
            onvif: onvif::Client::new(&cfg_camera, &cfg_user, &cfg_pass).ok(),
        }))
    }

    pub async fn recent(&self) -> Vec<Event> {
        self.log.lock().await.iter().rev().cloned().collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.live.subscribe()
    }

    async fn record(&self, kind: String, active: bool) {
        let ev = {
            let mut open = self.open.lock().await;
            let mut log = self.log.lock().await;
            transition(&mut open, &mut log, kind, active, unix_now())
        };
        let Some((ev, change)) = ev else { return };
        match change {
            Change::Started => self.push(&ev).await,
            Change::Ended => self.persist(&ev).await,
            Change::Resumed => {}
        }
        let _ = self.live.send(ev);
    }

    async fn persist(&self, ev: &Event) {
        let Ok(mut line) = serde_json::to_string(ev) else {
            return;
        };
        line.push('\n');
        let res = async {
            let mut f = tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.file)
                .await?;
            f.write_all(line.as_bytes()).await
        }
        .await;
        if let Err(e) = res {
            warn!(error = %e, "could not persist event");
        }
    }

    async fn push(&self, ev: &Event) {
        if !self.notify.contains(&ev.kind) {
            return;
        }
        if self
            .last_push
            .lock()
            .await
            .get(&ev.kind)
            .is_some_and(|t| t.elapsed() < NOTIFY_COOLDOWN)
        {
            return;
        }
        let (title, tag) = label(&ev.kind);
        let urgent = ev.kind == "tamper" || ev.kind == "glass";
        let body = format!("{title} at {}", self.cfg.camera_name);
        match self.send_ntfy(title, tag, urgent, body).await {
            Ok(()) => {
                // Only a delivered notification starts the cooldown.
                self.last_push
                    .lock()
                    .await
                    .insert(ev.kind.clone(), Instant::now());
                info!(kind = %ev.kind, "notification sent");
            }
            Err(e) => warn!(error = %e, "ntfy failed"),
        }
    }

    /// Sends a test notification; the error says what ntfy answered.
    pub async fn test_notification(&self) -> Result<(), String> {
        let body = format!("Test from {}: notifications work", self.cfg.camera_name);
        self.send_ntfy("tapocam test", "white_check_mark", false, body)
            .await
    }

    async fn send_ntfy(
        &self,
        title: &str,
        tag: &str,
        urgent: bool,
        body: String,
    ) -> Result<(), String> {
        let url = self
            .cfg
            .ntfy_url
            .as_deref()
            .ok_or("TAPOCAM_NTFY_URL is not set")?;
        let mut req = self
            .http
            .post(url)
            .header("Title", title)
            .header("Tags", tag)
            .header("Priority", if urgent { "high" } else { "default" })
            .body(body);
        if let Some(public) = &self.cfg.public_url {
            req = req.header("Click", format!("{public}/#events"));
        }
        if let Some(token) = &self.cfg.ntfy_token {
            req = req.bearer_auth(token);
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let detail = resp.text().await.unwrap_or_default();
        let hint = if self.cfg.ntfy_token.is_none() {
            " (no TAPOCAM_NTFY_TOKEN set)"
        } else {
            ""
        };
        Err(format!("ntfy answered {status}{hint}: {}", detail.trim()))
    }

    /// Keeps the camera clock right: at start, then every 6 hours.
    pub async fn run_clock_sync(self: Arc<Self>) {
        let Some(client) = &self.onvif else { return };
        loop {
            match client.sync_clock().await {
                Ok(()) => info!("camera clock synced"),
                Err(e) => warn!(error = %e, "camera clock sync failed"),
            }
            tokio::time::sleep(Duration::from_hours(6)).await;
        }
    }

    /// Releases the ONVIF subscription (call on shutdown).
    pub async fn close(&self) {
        if let (Some(client), Some(addr)) = (&self.onvif, self.subscription.lock().await.take()) {
            client.unsubscribe(&addr).await;
        }
    }

    /// Runs forever: subscribes, long-polls, re-subscribes on any error.
    #[expect(
        clippy::cognitive_complexity,
        reason = "tracing macros inflate the score"
    )]
    pub async fn run_onvif(self: Arc<Self>) {
        let Some(client) = &self.onvif else {
            return warn!("ONVIF client unavailable");
        };
        let mut seen: HashSet<String> = HashSet::new();
        loop {
            match client.subscribe().await {
                Ok(address) => {
                    *self.subscription.lock().await = Some(address.clone());
                    info!("ONVIF events subscribed");
                    self.pull_until_error(client, &address, &mut seen).await;
                    client.unsubscribe(&address).await;
                    *self.subscription.lock().await = None;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                Err(e) => {
                    warn!(error = %e, "ONVIF subscribe failed");
                    tokio::time::sleep(Duration::from_secs(15)).await;
                }
            }
        }
    }

    #[expect(
        clippy::cognitive_complexity,
        reason = "tracing macros inflate the score"
    )]
    async fn pull_until_error(
        &self,
        client: &onvif::Client,
        address: &str,
        seen: &mut HashSet<String>,
    ) {
        let mut renewed = Instant::now();
        loop {
            if renewed.elapsed() > Duration::from_secs(60) {
                if let Err(e) = client.renew(address).await {
                    return warn!(error = %e, "ONVIF renew failed");
                }
                renewed = Instant::now();
            }
            let batch = match client.pull(address).await {
                Ok(b) => b,
                Err(e) => return warn!(error = %e, "ONVIF pull failed"),
            };
            for n in batch {
                let shape = format!(
                    "{} {:?}",
                    n.topic,
                    n.items.iter().map(|(k, _)| k).collect::<Vec<_>>()
                );
                if seen.insert(shape) {
                    info!(topic = %n.topic, items = ?n.items, "new ONVIF event shape");
                }
                debug!(?n, "ONVIF");
                if let Some((kind, active)) = classify(&n) {
                    self.record(kind, active).await;
                }
            }
        }
    }
}

fn label(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "person" => ("Person detected", "bust_in_silhouette"),
        "pet" => ("Pet detected", "dog"),
        "vehicle" => ("Vehicle detected", "car"),
        "tamper" => ("Camera tampering", "warning"),
        "linecross" => ("Line crossed", "triangular_ruler"),
        "babycry" => ("Baby crying", "baby"),
        "bark" => ("Dog barking", "dog"),
        "meow" => ("Cat meowing", "cat"),
        "glass" => ("Glass breaking", "rotating_light"),
        "motion" => ("Motion detected", "eyes"),
        _ => ("Camera event", "bell"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_flicker_and_splits_gaps() {
        let (mut open, mut log) = (HashMap::new(), VecDeque::new());
        let k = || "person".to_owned();
        assert_eq!(
            transition(&mut open, &mut log, k(), true, 100).unwrap().1,
            Change::Started
        );
        assert!(transition(&mut open, &mut log, k(), true, 101).is_none());
        assert_eq!(
            transition(&mut open, &mut log, k(), false, 105).unwrap().1,
            Change::Ended
        );
        assert_eq!(
            transition(&mut open, &mut log, k(), true, 110).unwrap().1,
            Change::Resumed
        );
        transition(&mut open, &mut log, k(), false, 112);
        let (ev, c) = transition(&mut open, &mut log, k(), true, 200).unwrap();
        assert_eq!((ev.id, c), (2, Change::Started));
        assert_eq!(
            log.front().map(|e| (e.start, e.end)),
            Some((100, Some(112)))
        );
    }
}
