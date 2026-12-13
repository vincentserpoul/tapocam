use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::BroadcastStream;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::camera;
use crate::events::{Event, Events};
use crate::media::Quality;
use crate::rtc::{Feed, SignalError, Signaling};

#[derive(Debug)]
pub struct AppState {
    pub cfg: Arc<crate::config::Config>,
    pub camera: tapo::Client,
    pub signaling: Signaling,
    pub events: Arc<Events>,
}

type Shared = State<Arc<AppState>>;

pub fn router(state: Arc<AppState>, web_dir: &str, auth: Option<Arc<crate::auth::Auth>>) -> Router {
    let index = ServeFile::new(format!("{web_dir}/index.html"));
    let auth_routes = Router::new()
        .route("/auth/login", get(crate::auth::login))
        .route("/auth/callback", get(crate::auth::callback))
        .route("/auth/logout", get(crate::auth::logout))
        .with_state(auth.clone());
    Router::new()
        .route("/api/health", get(|| async { "ok" }))
        .route("/api/webrtc", post(webrtc))
        .route("/api/camera", post(camera_call))
        .route("/api/siren", post(siren))
        .route("/api/notify/test", post(notify_test))
        .route("/api/events", get(events))
        .route("/api/recordings/download", get(download))
        .route("/api/events/live", get(events_live))
        .fallback_service(
            ServeDir::new(web_dir)
                .precompressed_br()
                .precompressed_gzip()
                .fallback(index),
        )
        .with_state(state)
        .merge(auth_routes)
        .layer(axum::middleware::from_fn_with_state(
            auth,
            crate::auth::guard,
        ))
        .layer(TraceLayer::new_for_http())
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<tapo::Error> for ApiError {
    fn from(e: tapo::Error) -> Self {
        let status = match e {
            tapo::Error::BadCredentials | tapo::Error::LoginRejected { .. } => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            tapo::Error::Device { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            tapo::Error::Http(_) | tapo::Error::Json(_) | tapo::Error::Protocol(_) => {
                StatusCode::BAD_GATEWAY
            }
        };
        Self(status, e.to_string())
    }
}

#[derive(Debug, Deserialize)]
struct WebrtcQuery {
    quality: Option<Quality>,
    /// Set for SD playback (unix seconds).
    start: Option<u64>,
    end: Option<u64>,
    speed: Option<u32>,
}

/// WHEP-style: the body is the browser's SDP offer, the response its answer.
async fn webrtc(
    State(s): Shared,
    Query(q): Query<WebrtcQuery>,
    offer: String,
) -> Result<Response, ApiError> {
    let feed = match (q.start, q.end) {
        (Some(start), Some(end)) if end > start => Feed::Playback {
            start,
            end,
            speed: q.speed.unwrap_or(1).clamp(1, 16),
        },
        _ => Feed::Live(q.quality.unwrap_or(Quality::Sd)),
    };
    let answer = s
        .signaling
        .answer(&offer, feed)
        .await
        .map_err(|e| match e {
            SignalError::Offer(m) => ApiError(StatusCode::BAD_REQUEST, m),
            SignalError::Closed => ApiError(StatusCode::SERVICE_UNAVAILABLE, e.to_string()),
        })?;
    Ok(([("content-type", "application/sdp")], answer).into_response())
}

#[derive(Debug, Deserialize)]
struct Call {
    method: String,
    #[serde(default)]
    params: Value,
}

/// Batched control-API calls: `[{method, params}]` → `[{result} | {error}]`.
async fn camera_call(
    State(s): Shared,
    Json(calls): Json<Vec<Call>>,
) -> Result<Json<Vec<Value>>, ApiError> {
    if let Some(bad) = calls.iter().find(|c| !camera::allowed(&c.method)) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            format!("{} is not allowed", bad.method),
        ));
    }
    let reqs: Vec<tapo::Request> = calls
        .into_iter()
        .map(|c| tapo::Request::new(c.method, c.params))
        .collect();
    let out = s
        .camera
        .call_many(&reqs)
        .await
        .inspect_err(|e| tracing::warn!(error = %e, "camera call failed"))?;
    Ok(Json(
        out.into_iter()
            .map(|r| match r {
                Ok(v) => json!({ "result": v }),
                Err(e) => json!({ "error": e.to_string() }),
            })
            .collect(),
    ))
}

async fn events(State(s): Shared) -> Json<Vec<Event>> {
    Json(s.events.recent().await)
}

/// Server-sent events: one JSON `Event` per start or end.
async fn events_live(
    State(s): Shared,
) -> Sse<impl Stream<Item = Result<SseEvent, std::convert::Infallible>>> {
    let stream = BroadcastStream::new(s.events.subscribe()).filter_map(|e| async move {
        e.ok()
            .and_then(|e| SseEvent::default().json_data(e).ok())
            .map(Ok)
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Debug, Deserialize)]
struct Siren {
    on: bool,
}

/// Manual siren: a legacy `do` command the firmware takes outside `multipleRequest`.
async fn siren(State(s): Shared, Json(b): Json<Siren>) -> Result<Json<Value>, ApiError> {
    let action = if b.on { "start" } else { "stop" };
    Ok(Json(
        s.camera
            .call_do(json!({"msg_alarm":{"manual_msg_alarm":{"action":action}}}))
            .await?,
    ))
}

async fn notify_test(State(s): Shared) -> Result<&'static str, ApiError> {
    s.events
        .test_notification()
        .await
        .map(|()| "sent")
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, e))
}

#[derive(Debug, Deserialize)]
struct DownloadQuery {
    start: u64,
    end: u64,
}

/// The original recording (HEVC + G.711 in MPEG-TS), streamed as it downloads.
async fn download(State(s): Shared, Query(q): Query<DownloadQuery>) -> Result<Response, ApiError> {
    if q.end <= q.start || q.end.saturating_sub(q.start) > 6 * 3600 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "bad range".into()));
    }
    let mut session = tapo::MediaSession::connect(&s.cfg.camera, &s.cfg.password).await?;
    session
        .request(crate::playback::download_request(q.start, q.end))
        .await?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(16);
    tokio::spawn(async move {
        while let Some(part) = session.recv().await {
            let Ok(part) = part else { break };
            if part
                .json()
                .and_then(|j| j.pointer("/params/status").cloned())
                .is_some_and(|v| v == "finished")
            {
                break;
            }
            if let (Some(sess), Some(seq)) = (part.session, part.seq)
                && session.ack(sess, seq).await.is_err()
            {
                break;
            }
            if part.mime == "video/mp2t" && tx.send(Ok(part.data.into())).await.is_err() {
                break;
            }
        }
    });
    let body = axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx));
    let name = format!("attachment; filename=\"tapocam-{}.ts\"", q.start);
    Ok((
        [
            ("content-type", "video/mp2t".to_owned()),
            ("content-disposition", name),
        ],
        body,
    )
        .into_response())
}
