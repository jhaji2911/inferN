//! HTTP control routes for the source library. Every node serves them, so the
//! desktop and the phone ingest and search the same way against their own
//! replica; the mesh then replicates the change to paired devices.

use crate::{ingest, knowledge::KnowledgeSource, node::Node};
use axum::{
    extract::{DefaultBodyLimit, FromRef, Multipart, Path, Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 32 * 1024 * 1024;

type ApiError = (StatusCode, String);

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

#[derive(Deserialize)]
struct NoteIngest {
    title: String,
    body: String,
}

#[derive(Deserialize)]
struct UrlIngest {
    url: String,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Deserialize)]
struct SearchQuery {
    query: String,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    4
}

async fn list<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    Json(json!({
        "sources": node.knowledge().list(),
        "stats": node.knowledge().stats(),
        "replicas": node.knowledge_replicas(),
        "analysis": node.analysis_status(),
    }))
}

async fn domains<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    Json(json!({ "domains": node.knowledge().domains(), "analysis": node.analysis_status() }))
}

/// Start the local model summarising every source that has not been analysed.
#[derive(Deserialize, Default)]
struct AnalyseRequest {
    /// Analyse every source again, not only the new ones.
    #[serde(default)]
    redo: bool,
}

async fn analyse<S>(State(state): State<S>, body: Option<Json<AnalyseRequest>>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let queued = node.analyse_library(body.map_or(false, |Json(req)| req.redo));
    Json(json!({ "queued": queued, "analysis": node.analysis_status() }))
}

async fn packs<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    Json(json!({ "packs": crate::seed::list(Arc::<Node>::from_ref(&state).knowledge()) }))
}

#[derive(Deserialize)]
struct SeedRequest {
    pack: String,
    /// Also start the local model analysing the new sources.
    #[serde(default = "yes")]
    analyse: bool,
}

fn yes() -> bool {
    true
}

async fn seed<S>(State(state): State<S>, Json(req): Json<SeedRequest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let installed = crate::seed::install(node.knowledge(), &req.pack, node.name()).map_err(bad)?;
    node.knowledge_changed(format!("Installed {} starter documents", installed.len()));
    let queued = if req.analyse { node.analyse_library(false) } else { 0 };
    Ok(Json(json!({ "installed": installed.len(), "analysing": queued })))
}

/// Limits the source states, for a person to turn into watches.
async fn limits<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let limits = Arc::<Node>::from_ref(&state).suggest_limits(&id).await.map_err(bad)?;
    Ok(Json(json!({ "limits": limits })))
}

async fn get_source<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<KnowledgeSource>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    Arc::<Node>::from_ref(&state)
        .knowledge()
        .get(&id)
        .map(Json)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "source not found".into()))
}

async fn note<S>(State(state): State<S>, Json(req): Json<NoteIngest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let source = node.knowledge().put(&req.title, "note", "note", &ingest::tidy(&req.body), node.name()).map_err(bad)?;
    node.knowledge_changed(format!("Added note “{}”", source.title));
    node.publish("source.added", json!({ "source": source }));
    Ok(Json(json!({ "source": source })))
}

/// Accepts any number of files in one multipart request. Each file succeeds or
/// fails on its own, so one unreadable document does not sink the batch.
#[derive(Deserialize, Default)]
struct UploadQuery {
    /// Also describe photos with a vision model, here or on a paired device.
    #[serde(default)]
    describe: bool,
}

async fn upload<S>(State(state): State<S>, Query(options): Query<UploadQuery>, mut multipart: Multipart) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let mut results = Vec::new();
    while let Some(field) = multipart.next_field().await.map_err(|e| bad(format!("read upload: {e}")))? {
        let Some(filename) = field.file_name().map(str::to_string) else { continue };
        // Folder uploads send relative paths; the path stays the origin so two
        // files with the same name in different folders do not collide.
        let filename = filename.replace('\\', "/").trim_start_matches('/').to_string();
        let bytes = match field.bytes().await {
            Ok(bytes) => bytes,
            Err(e) => {
                results.push(json!({ "file": filename, "error": format!("upload failed: {e}") }));
                continue;
            }
        };
        let size = bytes.len();
        let worker = node.clone();
        let name = filename.clone();
        let describe = options.describe && ingest::looks_like_image(&name, &bytes);
        let outcome = tokio::task::spawn_blocking(move || {
            let base = name.rsplit('/').next().unwrap_or(&name);
            let title = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
            let read = ingest::extract(&name, &bytes, &|file, data| worker.recognize_anywhere(file, data));
            if !describe {
                return worker.knowledge().put(title, "file", &name, &read?, worker.name());
            }
            // A photo can show a gauge or a leak with no words in it, so the
            // description stands even when no text is found.
            let body = match (worker.describe_anywhere(&name, &bytes), read) {
                (Ok(seen), Ok(text)) => format!("Photo description:\n{seen}\n\nText in the photo:\n{text}"),
                (Ok(seen), Err(_)) => format!("Photo description:\n{seen}"),
                (Err(_), Ok(text)) => text,
                (Err(why), Err(read_error)) => return Err(format!("{read_error} Vision: {why}")),
            };
            worker.knowledge().put(title, "photo", &name, &body, worker.name())
        })
        .await
        .unwrap_or_else(|e| Err(format!("could not read this file: {e}")));
        results.push(match outcome {
            Ok(source) => {
                node.publish("source.added", json!({ "source": source }));
                json!({ "file": filename, "source": source, "bytes": size })
            }
            Err(error) => json!({ "file": filename, "error": error }),
        });
    }
    if results.is_empty() {
        return Err(bad("choose at least one file to ingest"));
    }
    let added = results.iter().filter(|r| r.get("source").is_some()).count();
    if added > 0 {
        node.knowledge_changed(format!("Ingested {added} file{}", if added == 1 { "" } else { "s" }));
    }
    Ok(Json(json!({ "results": results, "ingested": added, "failed": results.len() - added })))
}

async fn url<S>(State(state): State<S>, Json(req): Json<UrlIngest>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let address = req.url.trim().to_string();
    let worker = node.clone();
    let source = tokio::task::spawn_blocking(move || {
        let fetched = ingest::fetch_url(&address, MAX_DOWNLOAD_BYTES)?;
        let title = req.title.filter(|t| !t.trim().is_empty()).unwrap_or(fetched.title);
        worker.knowledge().put(&title, "url", &address, &fetched.body, worker.name())
    })
    .await
    .map_err(|e| bad(format!("could not read that document: {e}")))?
    .map_err(bad)?;
    node.knowledge_changed(format!("Ingested web source “{}”", source.title));
    node.publish("source.added", json!({ "source": source }));
    Ok(Json(json!({ "source": source })))
}

async fn remove<S>(State(state): State<S>, Path(id): Path<String>) -> Result<Json<Value>, ApiError>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let removed = node.knowledge().remove(&id).map_err(bad)?;
    if removed {
        node.knowledge_changed("Removed a source".into());
        node.publish("source.removed", json!({ "id": id }));
    }
    Ok(Json(json!({ "removed": removed })))
}

async fn search<S>(State(state): State<S>, Json(req): Json<SearchQuery>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    Json(json!({ "results": Arc::<Node>::from_ref(&state).knowledge().search(&req.query, req.limit) }))
}

/// Pull from every paired device now instead of waiting for the next refresh.
async fn sync<S>(State(state): State<S>) -> Json<Value>
where
    Arc<Node>: FromRef<S>,
{
    let node = Arc::<Node>::from_ref(&state);
    let worker = node.clone();
    let pulled = tokio::task::spawn_blocking(move || worker.sync_knowledge()).await.unwrap_or(0);
    Json(json!({ "pulled": pulled, "stats": node.knowledge().stats(), "replicas": node.knowledge_replicas() }))
}

pub fn router<S>() -> Router<S>
where
    Arc<Node>: FromRef<S>,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/", get(list::<S>))
        .route("/note", post(note::<S>))
        .route("/url", post(url::<S>))
        .route("/upload", post(upload::<S>).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)))
        .route("/search", post(search::<S>))
        .route("/sync", post(sync::<S>))
        .route("/domains", get(domains::<S>))
        .route("/analyse", post(analyse::<S>))
        .route("/seed", get(packs::<S>).post(seed::<S>))
        .route("/:id", get(get_source::<S>).delete(remove::<S>))
        .route("/:id/limits", post(limits::<S>))
}
