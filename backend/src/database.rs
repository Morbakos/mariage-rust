use std::{fs, path::Path};

use sqlx::{SqlitePool, sqlite::SqliteConnectOptions};

use crate::MediaKind;

pub(crate) async fn init_database() -> Result<SqlitePool, sqlx::Error> {
    fs::create_dir_all("../data")?;
    let options = SqliteConnectOptions::new()
        .filename("../data/medias.db")
        .create_if_missing(true);

    let pool = SqlitePool::connect_with(options).await?;

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS medias (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL
        )",
    )
    .execute(&pool)
    .await?;

    Ok(pool)
}

pub(crate) async fn insert_media(
    pool: &SqlitePool,
    path: &str,
    kind: &MediaKind,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "
        INSERT INTO medias(path, kind) VALUES (?,?)
        ON CONFLICT(path) DO NOTHING
        ",
    )
    .bind(path)
    .bind(kind.as_str())
    .execute(pool)
    .await?;

    Ok(result.rows_affected() == 1)
}

pub(crate) async fn count_medias(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT COUNT(id) FROM medias")
        .fetch_one(pool)
        .await
}
