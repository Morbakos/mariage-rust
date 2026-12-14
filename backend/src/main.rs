use axum::{
    Json, Router,
    extract::{Path as RoutePath, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use mime_guess::mime;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use walkdir::WalkDir;

use crate::MediaKind::Photo;

#[derive(Debug, Clone, Serialize, PartialEq)]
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

    // let _ = std::fs::create_dir_all("../medias/thumbnails");
    for file in state
        .files
        .iter()
        .filter(|file| file.path.contains("../medias/PRÉPARATIFS RETOUCHÉES") && file.kind == Photo)
        .cloned()
    {
        let path = Path::new(&file.path);
        let stem = path.file_stem().unwrap().to_os_string();
        let ext = path.extension().unwrap().to_os_string();
        let sub_dir = path.parent().unwrap().file_name().unwrap().to_os_string();

        let destination_path = format!(
            "../medias/thumbnails/{}/{}_thumbnail.{}",
            sub_dir.to_str().unwrap(),
            stem.to_str().unwrap(),
            ext.to_str().unwrap(),
        );

        match generate_thumbnail(path, Path::new(&destination_path)) {
            Ok(()) => println!("Generated thumbnail for {}", file.path),
            Err(e) => println!(
                "ERR: could not generate thumbnail for {} -> {}",
                file.path, e
            ),
        }
    }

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
    RoutePath(id): RoutePath<u32>,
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
    RoutePath(id): RoutePath<u32>,
    request: Request,
) -> Result<Response, StatusCode> {
    let media = state
        .files
        .iter()
        .find(|item| item.id == id)
        .ok_or(StatusCode::NOT_FOUND)?;

    let response = ServeFile::new(&media.path)
        .oneshot(request)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(response.into_response())
}

fn scan_medias() -> Vec<MediaFile> {
    let mut medias: Vec<MediaFile> = vec![];

    for entry in WalkDir::new("../medias").min_depth(1) {
        let entry = entry.expect("Unable to read entry");
        if entry.file_type().is_file() {
            let mime = classify_file(entry.path());
            if mime == MediaKind::Other {
                continue;
            }

            medias.push(MediaFile {
                id: medias.len() as u32 + 1,
                path: entry.path().display().to_string(),
                kind: mime,
            });
        }
    }

    medias
}

fn classify_file(path: &Path) -> MediaKind {
    match mime_guess::from_path(path).first() {
        Some(mime_type) if mime_type.type_() == mime::IMAGE => MediaKind::Photo,
        Some(mime_type) if mime_type.type_() == mime::VIDEO => MediaKind::Video,
        _ => MediaKind::Other,
    }
}

fn generate_thumbnail(source: &Path, destination: &Path) -> Result<(), image::ImageError> {
    println!(
        "Generating thumbnail for {:?}. Output will be saved at {:?}",
        source, destination
    );

    if let Some(parent) = destination.parent() {
        let _ = fs::create_dir_all(parent);
    }

    image::open(source)?.thumbnail(320, 320).save(destination)?;
    Ok(())
}
