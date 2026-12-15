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

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/media", get(list_medias))
        .route("/api/media/{id}", get(get_media))
        .route("/api/media/{id}/file", get(media_file))
        .route("/api/media/{id}/thumb", get(media_thumb))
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

async fn media_thumb(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<u32>,
    request: Request,
) -> Result<Response, StatusCode> {
    let media = find_media(&state.files.clone(), id)
        .map_err(|_| StatusCode::NOT_FOUND)
        .unwrap();

    if media.kind != Photo {
        return Err(StatusCode::NOT_FOUND);
    }

    let media_path = Path::new(&media.path);
    let thumb = thumbnail_path(media_path);

    if !thumb.exists() {
        let source = media_path.to_path_buf();
        let destination = thumb.clone();

        tokio::task::spawn_blocking(move || {
            generate_thumbnail(source.as_path(), destination.as_path())
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }

    let response = ServeFile::new(&thumb)
        .oneshot(request)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(response.into_response())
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
    println!("Thumbnail of {:?} saved at {:?}", source, destination);
    Ok(())
}

fn thumbnail_path(source: &Path) -> PathBuf {
    let prefix = source
        .strip_prefix("../medias")
        .expect("Could not remove prefix");
    Path::new("../cache/thumbnails").join(prefix)
}

fn find_media(files: &[MediaFile], id: u32) -> Result<MediaFile, StatusCode> {
    files
        .iter()
        .find(|media| media.id == id)
        .unwrap_or(StatusCode::NOT_FOUND)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_path_mirrors_structure() {
        assert_eq!(
            thumbnail_path(Path::new("../medias/PRÉPARATIFS RETOUCHÉES/VBR09166.jpg")),
            PathBuf::from("../cache/thumbnails/PRÉPARATIFS RETOUCHÉES/VBR09166.jpg")
        )
    }
}
