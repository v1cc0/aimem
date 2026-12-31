use std::path::{Path, PathBuf};

use aimem_core::{AimemDb, Drawer};
use anyhow::{Context, Result, bail};
use turso::Builder;

pub const KIND_KEY: &str = "database_kind";
pub const VERSION_KEY: &str = "database_version";
pub const KIND: &str = "aimem-codes";
pub const VERSION: &str = "1";

pub async fn mark(db: &AimemDb) -> Result<()> {
    let conn = db.conn()?;
    conn.execute(
        "INSERT INTO aimem_meta (key,value) VALUES (?1,?2), (?3,?4)",
        [KIND_KEY, KIND, VERSION_KEY, VERSION],
    )
    .await?;
    Ok(())
}

pub(crate) async fn open(path: &Path, read_only: bool) -> Result<turso::Database> {
    Builder::new_local(&path.to_string_lossy())
        .read_only(read_only)
        .experimental_index_method(true)
        .experimental_multiprocess_wal(true)
        .build()
        .await
        .with_context(|| format!("failed to open Codes database at {}", path.display()))
}

pub async fn is_marked(path: &Path) -> Result<bool> {
    let db = open(path, true).await?;
    let conn = db.connect()?;
    let mut rows = conn
        .query("SELECT value FROM aimem_meta WHERE key = ?1", [KIND_KEY])
        .await;
    let Ok(rows) = rows.as_mut() else {
        return Ok(false);
    };
    Ok(rows
        .next()
        .await?
        .and_then(|r| r.get_value(0).ok())
        .and_then(|v| v.as_text().cloned())
        .as_deref()
        == Some(KIND))
}

pub async fn verify(path: &Path) -> Result<()> {
    if !path.exists() {
        bail!("Codes database does not exist: {}", path.display());
    }
    let db = open(path, true).await?;
    verify_marker(&db.connect()?).await
}

pub(crate) async fn verify_marker(conn: &turso::Connection) -> Result<()> {
    let mut rows = conn
        .query("SELECT value FROM aimem_meta WHERE key = ?1", [KIND_KEY])
        .await
        .context("database has no AiMem marker; refusing to open it as Codes")?;
    let kind = rows
        .next()
        .await?
        .and_then(|r| r.get_value(0).ok())
        .and_then(|v| v.as_text().cloned());
    if kind.as_deref() != Some(KIND) {
        bail!("database is unmarked or has an unknown database kind; refusing Codes open");
    }
    let mut rows = conn
        .query("SELECT value FROM aimem_meta WHERE key = ?1", [VERSION_KEY])
        .await?;
    let version = rows
        .next()
        .await?
        .and_then(|r| r.get_value(0).ok())
        .and_then(|v| v.as_text().cloned());
    if version.as_deref() != Some(VERSION) {
        bail!(
            "unsupported Codes database version: {}",
            version.unwrap_or_else(|| "missing".into())
        );
    }
    Ok(())
}

pub(crate) fn canonical_uuid(uuid: &str) -> bool {
    uuid.len() == 36
        && uuid.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit() && !b.is_ascii_uppercase(),
        })
}

pub(crate) fn portable_source(s: &str) -> Option<(&str, String)> {
    let uuid = s.strip_prefix("aimem-project:")?;
    if !canonical_uuid(uuid) {
        return None;
    }
    Some((uuid, format!("pi_{}", uuid.replace('-', ""))))
}

pub(crate) fn is_portable_room(room: &str) -> bool {
    matches!(room, "experience" | "commits")
}

#[derive(Clone, Copy)]
enum DrawerRead<'a> {
    Inspect,
    Transfer(Option<&'a str>),
}

async fn portable_drawers(path: &Path, read: DrawerRead<'_>) -> Result<Vec<Drawer>> {
    let db = open(path, true).await?;
    let conn = db.connect()?;
    conn.execute_batch("BEGIN").await?;
    verify_marker(&conn).await?;
    if let DrawerRead::Transfer(project) = read
        && aimem_core::session::occupied(&conn, project).await?
    {
        bail!(
            "Codes transfer would omit session history or sync state; use a stopped-writer database backup or session export"
        );
    }
    let mut rows = conn.query("SELECT id,wing,room,content,parts,source_file,chunk_index,added_by,filed_at,embedding FROM drawers", ()).await?;
    let mut drawers = Vec::new();
    while let Some(row) = rows.next().await? {
        if !matches!(row.get_value(9)?, turso::Value::Null) {
            bail!("Codes transfer refuses databases with embeddings");
        }
        let text = |i| -> Result<String> {
            row.get_value(i)?
                .as_text()
                .cloned()
                .context("invalid text field in Codes Drawer")
        };
        let source = text(5)?;
        let (uuid, wing) = portable_source(&source).ok_or_else(|| {
            anyhow::anyhow!("Codes transfer requires Pi portable source_file labels")
        })?;
        let room = text(2)?;
        if text(1)? != wing || !is_portable_room(&room) {
            bail!("Codes transfer requires a Pi portable experience/commits Drawer");
        }
        if text(4)? != "[]" {
            bail!("Codes transfer refuses non-empty graph or multimodal fields");
        }
        drawers.push(Drawer {
            id: text(0)?,
            wing,
            room,
            content: text(3)?,
            parts: vec![],
            source_file: Some(format!("aimem-project:{uuid}")),
            chunk_index: row
                .get_value(6)?
                .as_integer()
                .copied()
                .context("invalid chunk index in Codes Drawer")?,
            added_by: text(7)?,
            filed_at: text(8)?,
        });
    }
    for table in ["entities", "triples"] {
        let mut rows = conn
            .query(&format!("SELECT 1 FROM {table} LIMIT 1"), ())
            .await?;
        if rows.next().await?.is_some() {
            bail!("Codes transfer refuses non-empty graph tables");
        }
    }
    Ok(drawers)
}

fn exact(a: &Drawer, b: &Drawer) -> bool {
    a.id == b.id
        && a.wing == b.wing
        && a.room == b.room
        && a.content == b.content
        && a.parts == b.parts
        && a.source_file == b.source_file
        && a.chunk_index == b.chunk_index
        && a.added_by == b.added_by
        && a.filed_at == b.filed_at
}

pub async fn transfer(output: &Path, inputs: &[PathBuf], project: Option<&str>) -> Result<()> {
    if let Some(project) = project
        && !canonical_uuid(project)
    {
        bail!("--project requires a canonical lowercase UUID");
    }
    if occupied(output) {
        bail!(
            "output database or sidecar already exists: {}",
            output.display()
        );
    }
    let source = project.map(|uuid| format!("aimem-project:{uuid}"));
    let mut by_id = std::collections::BTreeMap::<String, Drawer>::new();
    for input in inputs {
        for drawer in portable_drawers(input, DrawerRead::Transfer(project)).await? {
            if source
                .as_deref()
                .is_some_and(|label| drawer.source_file.as_deref() != Some(label))
            {
                continue;
            }
            if let Some(old) = by_id.get(&drawer.id) {
                if !exact(old, &drawer) {
                    bail!("conflicting records share Drawer ID {}", drawer.id);
                }
            } else {
                by_id.insert(drawer.id.clone(), drawer);
            }
        }
    }
    if let Some(uuid) = project
        && by_id.is_empty()
    {
        bail!("no records found for project {uuid}");
    }
    publish(output, by_id.values()).await
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

fn occupied(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
        || ["-wal", "-shm", "-tshm", "-journal"]
            .iter()
            .any(|suffix| std::fs::symlink_metadata(sidecar(path, suffix)).is_ok())
}

pub async fn publish<'a>(
    output: &Path,
    drawers: impl IntoIterator<Item = &'a Drawer>,
) -> Result<()> {
    if occupied(output) {
        bail!(
            "output database or sidecar already exists: {}",
            output.display()
        );
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    tokio::fs::create_dir_all(parent).await?;
    let staging = tempfile::tempdir_in(parent)?;
    let file = tempfile::NamedTempFile::new_in(staging.path())?;
    let path = file.path();
    {
        let db = AimemDb::open(path).await?;
        mark(&db).await?;
        for drawer in drawers {
            if !db.insert_drawer(drawer, None).await? {
                bail!("failed to copy Drawer {}", drawer.id);
            }
        }
        db.conn()?
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .await
            .context("failed to checkpoint Codes output before publication")?;
    }
    match tokio::fs::metadata(sidecar(path, "-wal")).await {
        Ok(wal) if wal.len() != 0 => bail!("Codes output still has uncheckpointed WAL data"),
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    if occupied(output) {
        bail!(
            "output database or sidecar already exists: {}",
            output.display()
        );
    }
    tokio::fs::hard_link(path, output).await.with_context(|| {
        format!(
            "could not publish Codes database without overwriting {}",
            output.display()
        )
    })?;
    Ok(())
}

pub async fn projects(input: &Path) -> Result<()> {
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for drawer in portable_drawers(input, DrawerRead::Inspect).await? {
        let uuid = drawer
            .source_file
            .as_deref()
            .and_then(|source| source.strip_prefix("aimem-project:"))
            .context("validated portable Drawer lost its project UUID")?
            .to_owned();
        *counts.entry(uuid).or_default() += 1;
    }
    for (uuid, count) in counts {
        println!("{uuid}\t{count}");
    }
    Ok(())
}

pub fn resolve_path(explicit: Option<&Path>) -> PathBuf {
    explicit
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("AIMEM_CODES_DB_PATH").map(PathBuf::from))
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".aimem/aimem-codes.db")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn marked_portable_database_round_trips_and_refuses_overwrite() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("input.db");
        let db = AimemDb::open(&input).await?;
        mark(&db).await?;
        let uuid = "11111111-1111-0111-8111-111111111111";
        let drawer = Drawer::new(
            "record-one",
            format!("pi_{}", uuid.replace('-', "")),
            "experience",
            "keep full content",
            "aimem-pi",
        )
        .with_source_file(format!("aimem-project:{uuid}"))
        .with_filed_at("2026-01-01T00:00:00Z");
        let mut commit = drawer.clone();
        commit.id = "record-two".into();
        commit.room = "commits".into();
        db.insert_drawer(&drawer, None).await?;
        db.insert_drawer(&commit, None).await?;
        drop(db);
        let output = dir.path().join("split.db");
        transfer(&output, std::slice::from_ref(&input), Some(uuid)).await?;
        let copied = portable_drawers(&output, DrawerRead::Inspect).await?;
        assert_eq!(copied.len(), 2);
        assert!(copied.iter().any(|copy| exact(copy, &drawer)));
        assert!(copied.iter().any(|copy| exact(copy, &commit)));
        assert!(
            transfer(&output, std::slice::from_ref(&input), Some(uuid))
                .await
                .is_err()
        );
        assert!(!sidecar(&output, "-wal").exists());
        let conflict = dir.path().join("conflict.db");
        let mut conflicting = drawer.clone();
        conflicting.content.push('!');
        publish(&conflict, [&conflicting]).await?;
        let rejected = dir.path().join("rejected.db");
        assert!(
            transfer(&rejected, &[input, conflict], None)
                .await
                .unwrap_err()
                .to_string()
                .contains("conflicting")
        );
        assert!(!rejected.exists());
        assert!(
            transfer(
                &rejected,
                &[output],
                Some("22222222-2222-2222-2222-222222222222")
            )
            .await
            .is_err()
        );
        assert!(!rejected.exists());
        Ok(())
    }

    #[tokio::test]
    async fn transfer_rejects_nonportable_room_and_mismatched_wing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let uuid = "11111111-1111-0111-8111-111111111111";
        let wing = "pi_11111111111101118111111111111111";
        let output = dir.path().join("output.db");
        for (wing, room) in [
            (wing, "other"),
            ("pi_22222222222222222222222222222222", "experience"),
        ] {
            let input = dir.path().join(format!("{room}.db"));
            let drawer = Drawer::new("record-one", wing, room, "content", "aimem-pi")
                .with_source_file(format!("aimem-project:{uuid}"));
            publish(&input, [&drawer]).await?;

            let err = transfer(&output, &[input], Some(uuid)).await.unwrap_err();
            assert_eq!(
                err.to_string(),
                "Codes transfer requires a Pi portable experience/commits Drawer",
                "{wing}/{room}"
            );
            assert!(!output.exists());
        }
        Ok(())
    }

    #[tokio::test]
    async fn refuses_unmarked_database_before_codes_open() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("generic.db");
        AimemDb::open(&path).await?;
        assert!(verify(&path).await.is_err());
        let db = AimemDb::open(&path).await?;
        mark(&db).await?;
        db.conn()?
            .execute(
                "UPDATE aimem_meta SET value = '2' WHERE key = ?1",
                [VERSION_KEY],
            )
            .await?;
        assert!(
            verify(&path)
                .await
                .unwrap_err()
                .to_string()
                .contains("unsupported Codes database version")
        );
        Ok(())
    }
}
