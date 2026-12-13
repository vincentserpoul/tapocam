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
use crate::rtc::{SignalError, Signaling};

#[derive(Debug)]
pub struct AppState {
    pub camera: tapo::Client,
    pub signaling: Signaling,
    pub events: Arc<Events>,
}

type Shared = State<Arc<AppState>>;

pub fn router(state: Arc<AppState>, web_dir: &str) -> Router {
    let index = ServeFile::new(format!("{web_dir}/index.html"));
    Router::new()
        .route("/api/webrtc", post(webrtc))
        .route("/api/camera", post(camera_call))
        .route("/api/siren", post(siren))
        .route("/api/events", get(events))
        .route("/api/events/live", get(events_live))
        .fallback_service(
            ServeDir::new(web_dir)
                .precompressed_br()
                .precompressed_gzip()
                .fallback(index),
        )
        .layer(TraceLayer::new_for_http())
        .with_state(state)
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
}

/// WHEP-style: the body is the browser's SDP offer, the response its answer.
async fn webrtc(
    State(s): Shared,
    Query(q): Query<WebrtcQuery>,
    offer: String,
) -> Result<Response, ApiError> {
    let answer = s
        .signaling
        .answer(&offer, q.quality.unwrap_or(Quality::Sd))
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
    let out = s.camera.call_many(&reqs).await?;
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
