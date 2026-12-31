use std::{path::Path, time::Duration};

use aimem_core::session::{MAX_REQUEST_BYTES, Request};
use anyhow::Result;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{codes, expand_home};

pub async fn serve(codes_mode: bool, path: Option<&Path>, project: Option<&str>) -> Result<()> {
    let result = request(codes_mode, path, project).await;
    let failed = result.is_err();
    let value = result.unwrap_or_else(|error| json!({"error":error}));
    let mut bytes = serde_json::to_vec(&value)?;
    bytes.push(b'\n');
    let mut stdout = tokio::io::stdout();
    stdout.write_all(&bytes).await?;
    stdout.flush().await?;
    if failed {
        std::process::exit(1);
    }
    Ok(())
}

async fn request(
    codes_mode: bool,
    path: Option<&Path>,
    project: Option<&str>,
) -> std::result::Result<Value, &'static str> {
    let path = path
        .filter(|_| codes_mode)
        .ok_or("codes_database_required")?;
    let project = project
        .filter(|id| codes::canonical_uuid(id))
        .ok_or("invalid_project")?;
    let mut input = Vec::new();
    tokio::io::stdin()
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut input)
        .await
        .map_err(|_| "invalid_request")?;
    let request = Request::parse(&input).map_err(|_| "invalid_request")?;
    let path = tokio::fs::canonicalize(expand_home(path))
        .await
        .map_err(|_| "codes_database_required")?;
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| "codes_database_required")?;
    if path.to_str().is_none() || !meta.is_file() {
        return Err("codes_database_required");
    }
    let db = codes::open(&path, true)
        .await
        .map_err(|_| "codes_database_required")?;
    let mut conn = db.connect().map_err(|_| "database_error")?;
    let timeout = Duration::from_secs(5);
    conn.busy_timeout(timeout).map_err(|_| "database_error")?;
    codes::verify_marker(&conn)
        .await
        .map_err(|_| "codes_database_required")?;
    if request.writes() {
        #[cfg(unix)]
        require_private_database(&path, &meta).await?;
        drop(conn);
        drop(db);
        let db = codes::open(&path, false)
            .await
            .map_err(|_| "database_error")?;
        conn = db.connect().map_err(|_| "database_error")?;
        conn.busy_timeout(timeout).map_err(|_| "database_error")?;
        codes::verify_marker(&conn)
            .await
            .map_err(|_| "codes_database_required")?;
    }
    request
        .execute(&mut conn, project)
        .await
        .map_err(|err| match err {
            aimem_core::session::Error::InvalidRequest => "invalid_request",
            aimem_core::session::Error::SyncEpochChanged => "sync_epoch_changed",
            aimem_core::session::Error::ConflictingItem => "conflicting_item",
            aimem_core::session::Error::Database(_) => "database_error",
        })
}

#[cfg(unix)]
async fn require_private_database(
    path: &Path,
    meta: &std::fs::Metadata,
) -> std::result::Result<(), &'static str> {
    use std::os::unix::fs::PermissionsExt;

    let error = "unsafe_database_permissions";
    let parent = path.parent().ok_or(error)?;
    let dir = tokio::fs::metadata(parent).await.map_err(|_| error)?;
    // Turso WAL files can contain session text and inherit the process umask.
    if meta.permissions().mode() & 0o077 != 0 || dir.permissions().mode() & 0o077 != 0 {
        return Err(error);
    }
    Ok(())
}
