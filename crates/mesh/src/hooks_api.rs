//! HTTP routes for webhooks: list, add or change, remove, send a test, and
//! the recent deliveries.

use crate::{hooks::{Hook, EVENTS}, node::Node};
use axum::{
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

type ApiError = (StatusCode, String);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

async fn list<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let events: Vec<Value> = EVENTS.iter().map(|(kind, about)| json!({ "kind": kind, "about": about })).collect();
    Json(json!({ "hooks": node.hooks().list(), "events": events, "waiting": node.hooks().waiting() }))
}

async fn put<S>(State(state): State<S>, Json(hook): Json<Hook>) -> Result<Json<Hook>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    Arc::<Node>::from_ref(&state).hooks().put(hook, now_ms()).map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn remove<S>(State(state): State<S>, Path(id): Path<String>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    Json(json!({ "removed": Arc::<Node>::from_ref(&state).hooks().remove(&id) }))
}

async fn test<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let delivery = tokio::task::spawn_blocking(move || node.test_hook(&id))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    Ok(Json(json!({ "delivery": delivery })))
}

async fn deliveries<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    Json(json!({ "deliveries": Arc::<Node>::from_ref(&state).hooks().deliveries() }))
}

pub fn router<S>() -> Router<S>
where
    Arc<Node>: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/", get(list::<S>).post(put::<S>))
        .route("/deliveries", get(deliveries::<S>))
        .route("/:id", axum::routing::delete(remove::<S>))
        .route("/:id/test", post(test::<S>))
}
