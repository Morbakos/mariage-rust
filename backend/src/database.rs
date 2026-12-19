// pub(crate) mod database {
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
    path: &Path,
    kind: &MediaKind,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "
        INSERT INTO medias(path, kind) VALUES (?,?)
        ",
    )
    .bind(path.to_str())
    .bind(format!("{:?}", kind))
    .execute(pool)
    .await?;

    Ok(())
}

pub(crate) async fn count_medias(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
    let result = sqlx::query_scalar(
        "
SELECT COUNT(id) FROM medias
    ",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    Ok(result)
}
// }
