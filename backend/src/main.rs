use axum::{
    Json, Router,
    extract::{Path as RoutePath, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use mime_guess::mime;
use serde::Serialize;
use sqlx::SqlitePool;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
use tokio::sync::Semaphore;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use walkdir::WalkDir;

mod database;

#[derive(Debug, Clone, Serialize, PartialEq)]
enum MediaKind {
    Photo,
    Video,
    Other,
}

impl MediaKind {
    fn as_str(&self) -> &'static str {
        match self {
            MediaKind::Photo => "Photo",
            MediaKind::Video => "Video",
            MediaKind::Other => "Other",
        }
    }
}

#[derive(Clone, Serialize)]
struct MediaFile {
    id: u32,
    #[serde(skip_serializing)]
    path: String,
    kind: MediaKind,
}

// Couche 1 : le verrou sur le fichier même
// Mutex de Tokio car requête asynchrone
type IndividualThumbnailLock = tokio::sync::Mutex<()>;

// Couche 2 : le partage du verrou entre les requêtes
type SharedIndividualLock = Arc<IndividualThumbnailLock>;

// Couche 3 : un verrou par miniature
// PathBuf = le chemin de la miniature
// SharedIndividualLock = le verrou partagé entre les threads sur une miniature particulière
type ThumbnailsLocksDictionary = HashMap<PathBuf, SharedIndividualLock>;

// Couche 4 : le verrou sur le dictionnaire de miniature
type LockedThumbnails = std::sync::Mutex<ThumbnailsLocksDictionary>;

// Couche 5 : partage du verrou entre tous les threads
type SharedLockedThumbnailDictionnary = Arc<LockedThumbnails>;

#[derive(Clone)]
struct AppState {
    files: Arc<Vec<MediaFile>>,
    thumb_locks: SharedLockedThumbnailDictionnary,
    semaphore: Arc<Semaphore>,
    pool: SqlitePool,
}

#[tokio::main]
async fn main() {
    let files = Arc::new(scan_medias());
    let maximum_amount_of_thumbnails_in_parallel = 5;

    let pool = database::init_database()
        .await
        .expect("Unable to create database file");

    println!(
        "Found {} medias in db",
        database::count_medias(&pool)
            .await
            .expect("Unable to retrieve media count")
    );

    let state = AppState {
        files,
        thumb_locks: Arc::new(std::sync::Mutex::new(HashMap::new())),
        semaphore: Arc::new(Semaphore::new(maximum_amount_of_thumbnails_in_parallel)),
        pool,
    };

    let background_state = state.clone();

    tokio::spawn(async move {
        let mut handles = vec![];

        for media in background_state.files.iter().cloned() {
            // let sem = semaphore.clone();
            let state = background_state.clone();
            handles.push(tokio::spawn(async move {
                // let _permit = sem.acquire_owned().await.unwrap();
                if let Err(e) = ensure_thumbnail(&state, &media).await {
                    eprintln!("Could not generate thumbnails for {} : {e}", media.path);
                }
            }));
        }

        for h in handles {
            if let Err(err) = h.await {
                eprintln!("Echec de la generation de la miniature {err}")
            }
        }

        println!("Prégénération des miniatures terminées");
    });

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
    let media = find_media(&state.files, id)?;
    Ok(Json(media))
}

async fn media_file(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<u32>,
    request: Request,
) -> Result<Response, StatusCode> {
    let media = find_media(&state.files, id)?;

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
    let media = find_media(&state.files, id)?;

    if media.kind == MediaKind::Other {
        return Err(StatusCode::NOT_FOUND);
    }

    let thumb = ensure_thumbnail(&state, &media)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let response = ServeFile::new(&thumb)
        .oneshot(request)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(response.into_response())
}

async fn ensure_thumbnail(state: &AppState, media: &MediaFile) -> Result<PathBuf, String> {
    let media_path = Path::new(&media.path);
    let thumb = thumbnail_path(media_path, &media.kind);
    let kind = media.kind.clone();

    if !thumb.exists() {
        let lock = {
            let mut locks = state.thumb_locks.lock().unwrap();
            locks.entry(thumb.clone()).or_default().clone()
        };

        let _guard = lock.lock().await;

        if !thumb.exists() {
            let _permit = state.semaphore.clone().acquire_owned().await.unwrap();
            let source = media_path.to_path_buf();
            let destination = thumb.clone();

            tokio::task::spawn_blocking(move || {
                if kind == MediaKind::Photo {
                    generate_thumbnail(&source, &destination).map_err(|e| e.to_string())
                } else {
                    generate_video_thumbnail(&source, &destination).map_err(|e| e.to_string())
                }
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        }
    }

    Ok(thumb)
}

fn generate_thumbnail(source: &Path, destination: &Path) -> Result<(), image::ImageError> {
    println!(
        "Generating thumbnail for {:?}. Output will be saved at {:?}",
        source, destination
    );

    if let Some(parent) = destination.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let format = image::ImageFormat::from_path(destination)?;
    let temp_path = PathBuf::from(format!("{}.part", destination.display()));
    image::open(source)?
        .thumbnail(320, 320)
        .save_with_format(&temp_path, format)?;

    fs::rename(temp_path, destination)?;

    println!("Thumbnail of {:?} saved at {:?}", source, destination);
    Ok(())
}

fn thumbnail_path(source: &Path, kind: &MediaKind) -> PathBuf {
    let prefix = source
        .strip_prefix("../medias")
        .expect("Could not remove prefix");

    if kind.clone() == MediaKind::Photo {
        Path::new("../cache/thumbnails").join(prefix)
    } else {
        Path::new("../cache/thumbnails").join(format!("{}.jpg", prefix.to_str().unwrap()))
    }
}

fn generate_video_thumbnail(source: &Path, destination: &Path) -> std::io::Result<()> {
    if let Some(parent) = destination.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let temp_path = destination.with_extension("part.jpg");

    for time in [5, 0] {
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-y",
                "-loglevel",
                "error",
                "-ss",
                &time.to_string(),
                "-i",
            ])
            .arg(source)
            .args(["-frames:v", "1", "-vf", "scale=320:-1"])
            .arg(&temp_path)
            .status()?;

        if !status.success() {
            return Err(std::io::Error::other("ffmpeg a échoué"));
        }

        if temp_path.exists() {
            fs::rename(&temp_path, destination)?;
            return Ok(());
        }
    }

    Err(std::io::Error::other(format!(
        "Unable to generate thumbnail for {}",
        source.display()
    )))
}

fn find_media(files: &[MediaFile], id: u32) -> Result<MediaFile, StatusCode> {
    files
        .iter()
        .find(|media| media.id == id)
        .ok_or(StatusCode::NOT_FOUND)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_path_mirrors_structure() {
        assert_eq!(
            thumbnail_path(Path::new("../medias/A/B.jpg"), &MediaKind::Photo),
            PathBuf::from("../cache/thumbnails/A/B.jpg")
        )
    }

    #[test]
    fn thumbnail_path_adds_jpg() {
        assert_eq!(
            thumbnail_path(Path::new("../medias/A.mp4"), &MediaKind::Video),
            PathBuf::from("../cache/thumbnails/A.mp4.jpg")
        )
    }
}
