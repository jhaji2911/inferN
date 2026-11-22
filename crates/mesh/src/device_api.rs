//! HTTP control routes for devices, under `/devices`.
//!
//! A driver registers its device with `POST /devices` (a manifest), reports
//! values to `/devices/:id/values`, and collects commands for controls that
//! target it from `/devices/:id/commands`.
use crate::{
    device::{self, Device, Permission},
    node::Node,
};
use axum::{
    extract::{FromRef, Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;

type ApiError = (StatusCode, String);

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn not_found() -> ApiError {
    (StatusCode::NOT_FOUND, "There is no device with that id.".to_string())
}

async fn list<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    Json(json!({ "devices": node.devices().list(), "commands": node.devices().commands() }))
}

async fn modules() -> Json<Value> {
    Json(json!({ "modules": device::modules() }))
}

#[derive(Deserialize)]
struct PutRequest {
    /// Make the device from a built-in module, with these overrides.
    #[serde(default)]
    from_module: Option<String>,
    #[serde(flatten)]
    device: Value,
}

/// Create a device from a module or a manifest (no id), or replace one (with id).
async fn put<S>(State(state): State<S>, Json(req): Json<PutRequest>) -> Result<Json<Device>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let device = match req.from_module {
        Some(module) => {
            let mut device = device::modules().into_iter().find(|m| m.id == module).ok_or_else(|| bad(format!("There is no module “{module}”.")))?.device;
            if let Some(name) = req.device["name"].as_str().filter(|n| !n.trim().is_empty()) {
                device.name = name.to_string();
            }
            if let Some(zone) = req.device["zone"].as_str() {
                device.zone = zone.to_string();
            }
            device
        }
        None => serde_json::from_value(req.device).map_err(|e| bad(format!("The manifest is not valid: {e}")))?,
    };
    if !device.id.is_empty() {
        return node.devices().put(device, crate::util::now_ms()).map(Json).map_err(bad);
    }
    node.add_device(device).map(Json).map_err(bad)
}

async fn remove<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let device = Arc::<Node>::from_ref(&state).remove_device(&id).ok_or_else(not_found)?;
    Ok(Json(json!({ "removed": device.id })))
}

#[derive(Deserialize)]
struct ValuesRequest {
    values: Map<String, Value>,
    #[serde(default)]
    source: String,
}

/// Values from a driver (or a person standing in for one).
async fn values<S>(State(state): State<S>, Path(id): Path<String>, Json(req): Json<ValuesRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let recorded = Arc::<Node>::from_ref(&state).device_values(&id, req.values, &req.source).await.map_err(bad)?;
    Ok(Json(json!({ "recorded": recorded })))
}

#[derive(Deserialize)]
struct ActuateRequest {
    #[serde(default)]
    value: Value,
    /// A person confirmed it, for controls that ask.
    #[serde(default)]
    confirmed: bool,
    #[serde(default)]
    by: String,
}

async fn actuate<S>(State(state): State<S>, Path((id, key)): Path<(String, String)>, Json(req): Json<ActuateRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let by = if req.by.trim().is_empty() { node.name().to_string() } else { req.by.trim().chars().take(60).collect() };
    let command = node.actuate(&id, &key, req.value, &by, req.confirmed).await.map_err(bad)?;
    Ok(Json(json!({ "command": command })))
}

#[derive(Deserialize)]
struct PermissionRequest {
    permission: Permission,
}

async fn permission<S>(State(state): State<S>, Path((id, key)): Path<(String, String)>, Json(req): Json<PermissionRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let control = Arc::<Node>::from_ref(&state).set_device_permission(&id, &key, req.permission).map_err(bad)?;
    Ok(Json(json!({ "control": control })))
}

#[derive(Deserialize)]
struct WatchRequest {
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
}

/// Start a watch on a numeric attribute.
async fn watch<S>(State(state): State<S>, Path((id, key)): Path<(String, String)>, Json(req): Json<WatchRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let watch = Arc::<Node>::from_ref(&state).watch_attribute(&id, &key, req.min, req.max).map_err(bad)?;
    Ok(Json(json!({ "watch": watch })))
}

/// A driver collects the commands queued for its device.
async fn collect<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    node.devices().get(&id).ok_or_else(not_found)?;
    Ok(Json(json!({ "commands": node.devices().collect(&id) })))
}

#[derive(Deserialize)]
struct DecideRequest {
    approve: bool,
    #[serde(default)]
    by: String,
}

async fn decide<S>(State(state): State<S>, Path(id): Path<String>, Json(req): Json<DecideRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let by = if req.by.trim().is_empty() { node.name().to_string() } else { req.by.trim().chars().take(60).collect() };
    let command = node.decide_command(&id, req.approve, &by).await.map_err(bad)?;
    Ok(Json(json!({ "command": command })))
}

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<Node>: FromRef<S>,
{
    Router::new()
        .route("/", get(list::<S>).post(put::<S>))
        .route("/modules", get(modules))
        .route("/commands/:id/decide", post(decide::<S>))
        .route("/:id", axum::routing::delete(remove::<S>))
        .route("/:id/values", post(values::<S>))
        .route("/:id/commands", get(collect::<S>))
        .route("/:id/controls/:key", post(actuate::<S>))
        .route("/:id/controls/:key/permission", post(permission::<S>))
        .route("/:id/attributes/:key/watch", post(watch::<S>))
}
