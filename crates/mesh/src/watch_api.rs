//! HTTP control routes for watches and their alerts, under `/watches`.
use crate::{node::Node, util::now_ms, watch::Watch};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, FromRef, Path, State},
    http::StatusCode,
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type ApiError = (StatusCode, String);

/// A camera frame; phones send JPEGs well under this.
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

async fn list<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    Json(json!({ "watches": node.watches().list(), "alerts": node.watches().alerts() }))
}

/// Create (no id) or replace (with id) a watch on this device.
async fn put<S>(State(state): State<S>, Json(watch): Json<Watch>) -> Result<Json<Watch>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    Arc::<Node>::from_ref(&state).watches().put(watch, now_ms()).map(Json).map_err(bad)
}

async fn remove<S>(State(state): State<S>, Path(id): Path<String>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    Json(json!({ "removed": Arc::<Node>::from_ref(&state).watches().remove(&id) }))
}

#[derive(Deserialize)]
struct ReadingRequest {
    value: f64,
    #[serde(default = "sure")]
    confidence: f32,
    #[serde(default)]
    source: String,
}

fn sure() -> f32 {
    1.0
}

/// A value from a sensor, plugin or person.
async fn reading<S>(State(state): State<S>, Path(id): Path<String>, Json(req): Json<ReadingRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let assessment = Arc::<Node>::from_ref(&state).watch_value(&id, req.value, req.confidence, &req.source).await.map_err(bad)?;
    Ok(Json(json!({ "assessment": assessment })))
}

/// A camera frame (the image bytes as the body); read on this device.
async fn frame<S>(State(state): State<S>, Path(id): Path<String>, body: Bytes) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    if body.is_empty() {
        return Err(bad("Send the camera frame as the request body."));
    }
    let assessment = Arc::<Node>::from_ref(&state).watch_frame(&id, body.to_vec()).await.map_err(bad)?;
    Ok(Json(json!({ "assessment": assessment })))
}

/// Bluetooth thermometers heard recently. Asking keeps scanners scanning for a minute.
async fn sensors<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let now = now_ms();
    let list: Vec<Value> = Arc::<Node>::from_ref(&state)
        .watches()
        .nearby_sensors(now)
        .into_iter()
        .map(|(reading, at)| json!({ "reading": reading, "seen_s_ago": now.saturating_sub(at) / 1000 }))
        .collect();
    Json(json!({ "sensors": list }))
}

#[derive(Deserialize)]
struct AdvertsRequest {
    adverts: Vec<crate::sensors::Advert>,
}

/// Raw advertisements from a scanner (a desktop, a phone, or a gateway).
async fn adverts<S>(State(state): State<S>, Json(req): Json<AdvertsRequest>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let decoded = Arc::<Node>::from_ref(&state).ingest_adverts(req.adverts).await;
    Json(json!({ "decoded": decoded }))
}

async fn alerts<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    Json(json!({ "alerts": Arc::<Node>::from_ref(&state).watches().alerts() }))
}

async fn ack<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let alert = Arc::<Node>::from_ref(&state).ack_alert(&id).ok_or((StatusCode::NOT_FOUND, "There is no alert with that id.".to_string()))?;
    Ok(Json(json!({ "alert": alert })))
}

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<Node>: FromRef<S>,
{
    Router::new()
        .route("/", get(list::<S>).post(put::<S>))
        .route("/alerts", get(alerts::<S>))
        .route("/sensors", get(sensors::<S>))
        .route("/sensors/adverts", post(adverts::<S>))
        .route("/alerts/:id/ack", post(ack::<S>))
        .route("/:id", delete(remove::<S>))
        .route("/:id/reading", post(reading::<S>))
        .route("/:id/frame", post(frame::<S>).layer(DefaultBodyLimit::max(MAX_FRAME_BYTES)))
}
