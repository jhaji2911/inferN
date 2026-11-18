//! HTTP control routes for deterministic workflows.

use crate::{node::Node, workflow::Workflow};
use axum::{
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type ApiError = (StatusCode, String);

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

async fn list<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    Json(json!({ "workflows": Arc::<Node>::from_ref(&state).workflows().list() }))
}

async fn get_one<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Workflow>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    Arc::<Node>::from_ref(&state).workflows().get(&id).map(Json).ok_or_else(|| (StatusCode::NOT_FOUND, "There is no workflow with that id.".into()))
}

/// Create or replace a custom workflow on this device.
async fn put_one<S>(State(state): State<S>, Path(id): Path<String>, Json(workflow): Json<Workflow>) -> Result<Json<Workflow>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    if workflow.id != id {
        return Err(bad("The id in the body must match the id in the address."));
    }
    Arc::<Node>::from_ref(&state).workflows().put(workflow).map(Json).map_err(bad)
}

async fn remove<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    if node.workflows().get(&id).is_some_and(|w| w.builtin) {
        return Err(bad("Built-in workflows cannot be removed."));
    }
    Ok(Json(json!({ "removed": node.workflows().remove(&id).map_err(bad)? })))
}

#[derive(Deserialize)]
struct RunRequest {
    #[serde(default)]
    inputs: Value,
    /// Ignore the recorded answer and run again.
    #[serde(default)]
    fresh: bool,
}

async fn run<S>(State(state): State<S>, Path(id): Path<String>, Json(req): Json<RunRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let run = node.run_workflow(&id, req.inputs, req.fresh).await.map_err(bad)?;
    Ok(Json(json!(run)))
}

pub fn router<S>() -> Router<S>
where
    Arc<Node>: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/", get(list::<S>))
        .route("/:id", get(get_one::<S>).put(put_one::<S>).delete(remove::<S>))
        .route("/:id/run", post(run::<S>))
}
