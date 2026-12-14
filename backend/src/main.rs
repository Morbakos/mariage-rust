use axum::{
    Json, Router,
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Serialize;
use std::sync::Arc;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use walkdir::WalkDir;

use crate::MediaKind::Photo;

#[derive(Debug, Clone, Serialize)]
enum MediaKind {
    Photo,
    Video,
    Other,
}

#[derive(Clone, Serialize)]
struct MediaFile {
    id: u32,
    path: String,
    kind: MediaKind,
}

#[derive(Clone)]
struct AppState {
    files: Arc<Vec<MediaFile>>,
}

#[tokio::main]
async fn main() {
    let state = AppState {
        files: Arc::new(scan_medias()),
    };

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/media", get(list_medias))
        .route("/api/media/{id}", get(get_media))
        .route("/api/media/{id}/file", get(media_file))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000")
        .await
        .unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn health() -> &'static str {
    "ok"
}

async fn list_medias(State(state): State<AppState>) -> Json<Vec<MediaFile>> {
    Json(state.files.to_vec())
}

async fn get_media(
    State(state): State<AppState>,
    Path(id): Path<u32>,
) -> Result<Json<MediaFile>, StatusCode> {
    let item = state
        .files
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;

    Ok(Json(item))
}

async fn media_file(
    State(state): State<AppState>,
    Path(id): Path<u32>,
    request: Request,
) -> Result<Response, StatusCode> {
    let media = state
        .files
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or(StatusCode::NOT_FOUND)?;

    let response = ServeFile::new(&media.path)
        .oneshot(request)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR);

    Ok(response.into_response())
}

fn scan_medias() -> Vec<MediaFile> {
    let mut medias: Vec<MediaFile> = vec![];

    for entry in WalkDir::new("../medias").min_depth(1) {
        let entry = entry.expect("Unable to read entry");
        if entry.file_type().is_file() {
            medias.push(MediaFile {
                id: medias.len() as u32 + 1,
                path: entry.path().display().to_string(),
                kind: Photo,
            });
        }
    }

    medias
}
