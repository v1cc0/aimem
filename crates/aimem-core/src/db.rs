//! AimemDb — Turso connection wrapper + schema bootstrap.
//!
//! # Overview
//!
//! [`AimemDb`] wraps a [`turso::Database`] and owns the full schema lifecycle.
//! It is cheaply cloneable (Arc-backed internally) and safe to share across
//! async tasks.
//!
//! ## Schema
//!
//! Three tables live in one file:
//!
//! | Table | Purpose |
//! |-------|---------|
//! | `drawers` | Verbatim text chunks + `vector32` embeddings |
//! | `entities` | Knowledge-graph entity nodes |
//! | `triples` | Temporal (subject→predicate→object) edges |
//!
//! ## Example
//!
//! ```rust,no_run
//! use aimem_core::{Drawer, AimemDb};
//! use chrono::Utc;
//!
//! # #[tokio::main] async fn main() -> anyhow::Result<()> {
//! // In-memory DB — perfect for tests
//! let db = AimemDb::memory().await?;
//!
//! let drawer = Drawer::new(
//!     "d_001",
//!     "my_project",
//!     "decisions",
//!     "We chose Turso for native vector support.",
//!     "claude",
//! )
//! .with_filed_at(Utc::now().to_rfc3339());
//!
//! let inserted = db.insert_drawer(&drawer, None).await?;
//! assert!(inserted);
//! assert_eq!(db.drawer_count().await?, 1);
//! # Ok(())
//! # }
//! ```

use std::future::Future;
use std::path::Path;
use std::time::Instant;

use thiserror::Error;
use turso::{Builder, Connection, Database};

use crate::blocking_io;
use crate::embedder::{GEMINI_EMBED_MODEL, GEMINI_EMBED_PROVIDER};
use crate::types::{Entity, Triple};

mod drawers;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("Turso error: {0}")]
    Turso(#[from] turso::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Type conversion: {0}")]
    Conversion(String),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("Embedding dimension mismatch: store uses {expected}, attempted {actual}")]
    EmbeddingDimensionMismatch { expected: usize, actual: usize },
    #[error(
        "Embedding model mismatch: store uses {expected_provider}/{expected_model}, attempted {actual_provider}/{actual_model}"
    )]
    EmbeddingModelMismatch {
        expected_provider: String,
        expected_model: String,
        actual_provider: String,
        actual_model: String,
    },
}

pub type DbResult<T> = Result<T, DbError>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbeddingStoreProfile {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub dimension: Option<usize>,
}

/// SQL to initialize all tables.
const INIT_SQL: &str = "
CREATE TABLE IF NOT EXISTS drawers (
    id          TEXT PRIMARY KEY,
    wing        TEXT NOT NULL,
    room        TEXT NOT NULL,
    content     TEXT NOT NULL,
    parts       TEXT NOT NULL DEFAULT '[]',
    embedding   BLOB,
    source_file TEXT,
    chunk_index INTEGER NOT NULL DEFAULT 0,
    added_by    TEXT    NOT NULL DEFAULT 'aimem',
    filed_at    TEXT    NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS idx_drawers_wing     ON drawers(wing);
CREATE INDEX IF NOT EXISTS idx_drawers_room     ON drawers(room);
CREATE INDEX IF NOT EXISTS idx_drawers_wing_room ON drawers(wing, room);
CREATE INDEX IF NOT EXISTS idx_drawers_source   ON drawers(source_file);

CREATE TABLE IF NOT EXISTS drawers_fts (
    drawer_id    TEXT PRIMARY KEY,
    search_text  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_drawers_fts ON drawers_fts USING fts(search_text);

CREATE TABLE IF NOT EXISTS aimem_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS entities (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    type        TEXT NOT NULL DEFAULT 'unknown',
    properties  TEXT NOT NULL DEFAULT '{}',
    created_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS triples (
    id            TEXT PRIMARY KEY,
    subject       TEXT NOT NULL,
    predicate     TEXT NOT NULL,
    object        TEXT NOT NULL,
    valid_from    TEXT,
    valid_to      TEXT,
    confidence    REAL NOT NULL DEFAULT 1.0,
    source_closet TEXT,
    source_file   TEXT,
    extracted_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    FOREIGN KEY (subject) REFERENCES entities(id),
    FOREIGN KEY (object)  REFERENCES entities(id)
);

CREATE INDEX IF NOT EXISTS idx_triples_subject   ON triples(subject);
CREATE INDEX IF NOT EXISTS idx_triples_object    ON triples(object);
CREATE INDEX IF NOT EXISTS idx_triples_predicate ON triples(predicate);
CREATE INDEX IF NOT EXISTS idx_triples_valid     ON triples(valid_from, valid_to);
";

const DB_BUSY_TIMEOUT_MS: u64 = 5_000;
const DB_WRITE_RETRY_LIMIT: usize = 8;

/// Shared Turso database handle.
///
/// Clone is cheap — the underlying `Database` is `Arc`-wrapped.
#[derive(Clone)]
pub struct AimemDb {
    db: Database,
    read_conn: Connection,
}

impl std::fmt::Debug for AimemDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AimemDb").finish_non_exhaustive()
    }
}

impl AimemDb {
    /// Open (or create) the AiMem DB at the given path and run schema migrations.
    pub async fn open(path: impl AsRef<Path>) -> DbResult<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            blocking_io::create_dir_all(parent).await?;
        }

        let path_str = path.to_string_lossy();
        let db = Builder::new_local(path_str.as_ref())
            .experimental_index_method(true)
            .experimental_multiprocess_wal(true)
            .build()
            .await?;
        let bootstrap_conn = db.connect()?;
        Self::configure_write_conn(&bootstrap_conn).await?;
        Self::migrate_conn(&bootstrap_conn).await?;
        let read_conn = db.connect()?;
        Self::configure_read_conn(&read_conn).await?;
        Ok(Self { db, read_conn })
    }

    /// Open an in-memory DB (for tests).
    pub async fn memory() -> DbResult<Self> {
        let db = Builder::new_local(":memory:")
            .experimental_index_method(true)
            .build()
            .await?;
        let bootstrap_conn = db.connect()?;
        Self::configure_write_conn(&bootstrap_conn).await?;
        Self::migrate_conn(&bootstrap_conn).await?;
        let read_conn = db.connect()?;
        Self::configure_read_conn(&read_conn).await?;
        Ok(Self { db, read_conn })
    }

    /// Acquire a write-capable connection from the database.
    ///
    /// Kept write-capable for backward compatibility with existing callers.
    pub fn conn(&self) -> DbResult<Connection> {
        Ok(self.db.connect()?)
    }

    pub(crate) fn read_conn(&self) -> DbResult<Connection> {
        Ok(self.read_conn.clone())
    }

    async fn configure_write_conn(conn: &Connection) -> DbResult<()> {
        conn.pragma_update("busy_timeout", DB_BUSY_TIMEOUT_MS)
            .await?;
        Ok(())
    }

    async fn configure_read_conn(conn: &Connection) -> DbResult<()> {
        conn.pragma_update("busy_timeout", DB_BUSY_TIMEOUT_MS)
            .await?;
        conn.pragma_update("query_only", 1).await?;
        Ok(())
    }

    /// Run schema bootstrap — idempotent (`CREATE TABLE IF NOT EXISTS`).
    async fn migrate_conn(conn: &Connection) -> DbResult<()> {
        conn.execute_batch(INIT_SQL).await?;

        if let Err(err) = conn
            .execute(
                "ALTER TABLE drawers ADD COLUMN parts TEXT NOT NULL DEFAULT '[]'",
                (),
            )
            .await
        {
            let msg = err.to_string();
            if !msg.contains("duplicate column name: parts") {
                return Err(err.into());
            }
        }

        Self::sync_drawers_fts(conn).await?;

        Ok(())
    }

    async fn sync_drawers_fts(conn: &Connection) -> DbResult<()> {
        conn.execute(
            "INSERT OR IGNORE INTO drawers_fts (drawer_id, search_text) \
             SELECT id, content FROM drawers",
            (),
        )
        .await?;
        conn.execute(
            "DELETE FROM drawers_fts WHERE drawer_id NOT IN (SELECT id FROM drawers)",
            (),
        )
        .await?;
        Ok(())
    }

    async fn meta_value(&self, key: &str) -> DbResult<Option<String>> {
        let conn = self.read_conn()?;
        let mut rows = conn
            .query("SELECT value FROM aimem_meta WHERE key = ?1 LIMIT 1", [key])
            .await?;
        let Some(row) = rows.next().await? else {
            return Ok(None);
        };
        Ok(Some(val_to_string(&row, 0)?))
    }

    async fn set_meta_value(&self, key: &str, value: &str) -> DbResult<()> {
        self.with_write_retry("set_meta_value", move |conn| async move {
            conn.execute(
                "INSERT OR REPLACE INTO aimem_meta (key, value) VALUES (?1, ?2)",
                [key, value],
            )
            .await?;
            Ok(())
        })
        .await
    }

    fn infer_profile_from_dimension(dim: usize) -> Option<(&'static str, &'static str)> {
        match dim {
            // Dimension-only records predate EmbeddingGemma; preserve their original identity.
            384 => Some(("fastembed", "all-MiniLM-L6-v2")),
            768 => Some((GEMINI_EMBED_PROVIDER, GEMINI_EMBED_MODEL)),
            _ => None,
        }
    }

    async fn with_write_retry<T, F, Fut>(&self, label: &'static str, op: F) -> DbResult<T>
    where
        F: Fn(Connection) -> Fut,
        Fut: Future<Output = DbResult<T>>,
    {
        let started_at = Instant::now();
        let mut attempt = 0;
        loop {
            attempt += 1;
            let conn = self.conn()?;
            conn.pragma_update("busy_timeout", DB_BUSY_TIMEOUT_MS)
                .await?;
            match conn.execute("BEGIN IMMEDIATE", ()).await {
                Ok(_) => {}
                Err(err) if is_retryable_turso_write_error(&err) => {
                    let elapsed_ms = started_at.elapsed().as_millis() as u64;
                    if attempt == DB_WRITE_RETRY_LIMIT {
                        tracing::warn!(
                            target: "aimem::db",
                            op = label,
                            attempt,
                            max_attempts = DB_WRITE_RETRY_LIMIT,
                            elapsed_ms,
                            kind = turso_write_error_kind(&err),
                            error = %err,
                            "AimemDb write transaction could not start before retry budget was exhausted"
                        );
                        return Err(DbError::Turso(err));
                    }
                    tracing::warn!(
                        target: "aimem::db",
                        op = label,
                        attempt,
                        max_attempts = DB_WRITE_RETRY_LIMIT,
                        elapsed_ms,
                        kind = turso_write_error_kind(&err),
                        error = %err,
                        "AimemDb write transaction could not start; retrying"
                    );
                    tokio::task::yield_now().await;
                    continue;
                }
                Err(err) => return Err(DbError::Turso(err)),
            }

            match op(conn.clone()).await {
                Ok(value) => match conn.execute("COMMIT", ()).await {
                    Ok(_) => {
                        conn.cacheflush()?;
                        if attempt > 1 {
                            tracing::info!(
                                target: "aimem::db",
                                op = label,
                                attempts = attempt,
                                elapsed_ms = started_at.elapsed().as_millis() as u64,
                                "AimemDb write transaction succeeded after retries"
                            );
                        }
                        return Ok(value);
                    }
                    Err(err) if is_retryable_turso_write_error(&err) => {
                        let _ = conn.execute("ROLLBACK", ()).await;
                        let elapsed_ms = started_at.elapsed().as_millis() as u64;
                        if attempt == DB_WRITE_RETRY_LIMIT {
                            tracing::warn!(
                                target: "aimem::db",
                                op = label,
                                attempt,
                                max_attempts = DB_WRITE_RETRY_LIMIT,
                                elapsed_ms,
                                kind = turso_write_error_kind(&err),
                                error = %err,
                                "AimemDb write transaction kept retrying until the retry budget was exhausted"
                            );
                        } else {
                            tracing::warn!(
                                target: "aimem::db",
                                op = label,
                                attempt,
                                max_attempts = DB_WRITE_RETRY_LIMIT,
                                elapsed_ms,
                                kind = turso_write_error_kind(&err),
                                error = %err,
                                "AimemDb write transaction commit failed; retrying"
                            );
                        }
                        tokio::task::yield_now().await;
                        if attempt == DB_WRITE_RETRY_LIMIT {
                            return Err(DbError::Turso(err));
                        }
                    }
                    Err(err) => {
                        let _ = conn.execute("ROLLBACK", ()).await;
                        return Err(DbError::Turso(err));
                    }
                },
                Err(err) => {
                    let _ = conn.execute("ROLLBACK", ()).await;
                    return Err(err);
                }
            }
        }
    }

    /// Return the configured embedding dimension, inferring it from existing
    /// stored vectors when upgrading older databases that predate metadata.
    pub async fn embedding_dimension(&self) -> DbResult<Option<usize>> {
        if let Some(raw) = self.meta_value("embedding_dim").await? {
            let dim = raw.parse::<usize>().map_err(|err| {
                DbError::Conversion(format!("invalid embedding_dim metadata {raw:?}: {err}"))
            })?;
            return Ok(Some(dim));
        }

        let conn = self.read_conn()?;

        let mut rows = conn
            .query(
                "SELECT length(embedding) FROM drawers WHERE embedding IS NOT NULL LIMIT 1",
                (),
            )
            .await?;
        let Some(row) = rows.next().await? else {
            return Ok(None);
        };

        let bytes = row.get_value(0)?.as_integer().copied().ok_or_else(|| {
            DbError::Conversion("length(embedding) did not return an integer".to_string())
        })?;
        if bytes <= 0 || bytes % 4 != 0 {
            return Err(DbError::Conversion(format!(
                "unexpected embedding blob length {bytes}; cannot infer dimension"
            )));
        }

        let dim = (bytes / 4) as usize;
        self.set_meta_value("embedding_dim", &dim.to_string())
            .await?;
        Ok(Some(dim))
    }

    pub async fn embedding_profile(&self) -> DbResult<EmbeddingStoreProfile> {
        let dimension = self.embedding_dimension().await?;
        let mut provider = self.meta_value("embedding_provider").await?;
        let mut model = self.meta_value("embedding_model").await?;

        if let Some(dim) = dimension {
            if let Some((inferred_provider, inferred_model)) =
                Self::infer_profile_from_dimension(dim)
            {
                if provider.is_none() {
                    self.set_meta_value("embedding_provider", inferred_provider)
                        .await?;
                    provider = Some(inferred_provider.to_string());
                }
                if model.is_none() {
                    self.set_meta_value("embedding_model", inferred_model)
                        .await?;
                    model = Some(inferred_model.to_string());
                }
            }
        }

        Ok(EmbeddingStoreProfile {
            provider,
            model,
            dimension,
        })
    }

    /// Validate that a query vector matches the store dimension when known.
    pub async fn assert_embedding_dimension(&self, dim: usize) -> DbResult<()> {
        if let Some(expected) = self.embedding_dimension().await? {
            if expected != dim {
                return Err(DbError::EmbeddingDimensionMismatch {
                    expected,
                    actual: dim,
                });
            }
        }
        Ok(())
    }

    pub async fn assert_embedding_profile(
        &self,
        dim: usize,
        provider: &str,
        model: &str,
    ) -> DbResult<()> {
        let profile = self.embedding_profile().await?;
        if let Some(expected) = profile.dimension {
            if expected != dim {
                return Err(DbError::EmbeddingDimensionMismatch {
                    expected,
                    actual: dim,
                });
            }
        }

        if let (Some(expected_provider), Some(expected_model)) = (profile.provider, profile.model) {
            if expected_provider != provider || expected_model != model {
                return Err(DbError::EmbeddingModelMismatch {
                    expected_provider,
                    expected_model,
                    actual_provider: provider.to_string(),
                    actual_model: model.to_string(),
                });
            }
        }

        Ok(())
    }

    /// Validate or initialize the store dimension before writing an embedding.
    async fn ensure_embedding_dimension_for_write(&self, dim: usize) -> DbResult<()> {
        if let Some(expected) = self.embedding_dimension().await? {
            if expected != dim {
                return Err(DbError::EmbeddingDimensionMismatch {
                    expected,
                    actual: dim,
                });
            }
            return Ok(());
        }

        self.set_meta_value("embedding_dim", &dim.to_string()).await
    }

    async fn ensure_embedding_profile_for_write(
        &self,
        dim: usize,
        provider: &str,
        model: &str,
    ) -> DbResult<()> {
        let profile = self.embedding_profile().await?;
        if let Some(expected) = profile.dimension {
            if expected != dim {
                return Err(DbError::EmbeddingDimensionMismatch {
                    expected,
                    actual: dim,
                });
            }
        }

        if let (Some(expected_provider), Some(expected_model)) =
            (profile.provider.clone(), profile.model.clone())
        {
            if expected_provider != provider || expected_model != model {
                return Err(DbError::EmbeddingModelMismatch {
                    expected_provider,
                    expected_model,
                    actual_provider: provider.to_string(),
                    actual_model: model.to_string(),
                });
            }
        }

        self.set_meta_value("embedding_dim", &dim.to_string())
            .await?;
        self.set_meta_value("embedding_provider", provider).await?;
        self.set_meta_value("embedding_model", model).await?;
        Ok(())
    }

    // ──────────────────────────────────────────────────────────────────────
    // Entity / Triple operations (delegated to knowledge module)
    // ──────────────────────────────────────────────────────────────────────

    /// Insert or replace an entity.
    pub async fn upsert_entity(&self, entity: &Entity) -> DbResult<()> {
        self.with_write_retry("upsert_entity", move |conn| async move {
            conn.execute(
                "INSERT OR REPLACE INTO entities (id, name, type, properties, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                turso::params![
                    entity.id.as_str(),
                    entity.name.as_str(),
                    entity.entity_type.as_str(),
                    entity.properties.as_str(),
                    entity.created_at.as_str(),
                ],
            )
            .await?;
            Ok(())
        })
        .await
    }

    pub(crate) async fn ensure_entity(&self, id: &str, name: &str) -> DbResult<()> {
        let created_at = chrono::Utc::now().to_rfc3339();
        let created_at = created_at.as_str();
        self.with_write_retry("ensure_entity", move |conn| async move {
            conn.execute(
                "INSERT INTO entities (id, name, created_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(id) DO NOTHING",
                [id, name, created_at],
            )
            .await?;
            Ok(())
        })
        .await
    }

    /// Insert a triple (ignore if already exists).
    pub async fn insert_triple(&self, triple: &Triple) -> DbResult<bool> {
        self.with_write_retry("insert_triple", move |conn| async move {
            let n = conn
                .execute(
                    "INSERT OR IGNORE INTO triples \
                     (id, subject, predicate, object, valid_from, valid_to, confidence, \
                      source_closet, source_file, extracted_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    turso::params![
                        triple.id.as_str(),
                        triple.subject.as_str(),
                        triple.predicate.as_str(),
                        triple.object.as_str(),
                        triple.valid_from.as_deref(),
                        triple.valid_to.as_deref(),
                        triple.confidence,
                        triple.source_closet.as_deref(),
                        triple.source_file.as_deref(),
                        triple.extracted_at.as_str(),
                    ],
                )
                .await?;
            Ok(n > 0)
        })
        .await
    }

    /// Mark a triple as expired (set valid_to).
    pub async fn invalidate_triple(
        &self,
        subject: &str,
        predicate: &str,
        object: &str,
        ended: &str,
    ) -> DbResult<u64> {
        self.with_write_retry("invalidate_triple", move |conn| async move {
            let n = conn
                .execute(
                    "UPDATE triples SET valid_to = ?1 \
                     WHERE subject = ?2 AND predicate = ?3 AND object = ?4 AND valid_to IS NULL",
                    turso::params![ended, subject, predicate, object],
                )
                .await?;
            Ok(n)
        })
        .await
    }
}

// ──────────────────────────────────────────────────────────────────────────
// Row helpers
// ──────────────────────────────────────────────────────────────────────────

pub(crate) fn val_str(row: &turso::Row, idx: usize) -> String {
    match row.get_value(idx) {
        Ok(turso::Value::Text(s)) => s,
        Ok(turso::Value::Null) | Err(_) => String::new(),
        Ok(v) => format!("{v:?}"),
    }
}

fn val_to_string(row: &turso::Row, idx: usize) -> DbResult<String> {
    match row.get_value(idx)? {
        turso::Value::Text(s) => Ok(s),
        turso::Value::Null => Ok(String::new()),
        turso::Value::Integer(i) => Ok(i.to_string()),
        turso::Value::Real(f) => Ok(f.to_string()),
        turso::Value::Blob(_) => Ok(String::new()),
    }
}

fn is_retryable_turso_write_error(err: &turso::Error) -> bool {
    matches!(err, turso::Error::Busy(_) | turso::Error::BusySnapshot(_))
        || matches!(err, turso::Error::Error(msg) if msg.contains("conflict"))
}

fn turso_write_error_kind(err: &turso::Error) -> &'static str {
    match err {
        turso::Error::Busy(_) => "busy",
        turso::Error::BusySnapshot(_) => "busy_snapshot",
        turso::Error::Error(msg) if msg.contains("conflict") => "conflict",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn val_str_preserves_text_and_formats_non_text_values() {
        let db = AimemDb::memory().await.unwrap();
        let conn = db.read_conn().unwrap();
        let mut rows = conn.query("SELECT '  中文  ', NULL, 42", ()).await.unwrap();
        let row = rows.next().await.unwrap().unwrap();

        assert_eq!(val_str(&row, 0), "  中文  ");
        assert_eq!(val_str(&row, 1), "");
        assert_eq!(val_str(&row, 2), "Integer(42)");
        assert_eq!(val_str(&row, 3), "");
    }

    #[test]
    fn turso_write_error_kind_classifies_busy_variants_and_conflicts() {
        assert_eq!(
            turso_write_error_kind(&turso::Error::Busy("busy".to_string())),
            "busy"
        );
        assert_eq!(
            turso_write_error_kind(&turso::Error::BusySnapshot("snapshot".to_string())),
            "busy_snapshot"
        );
        assert_eq!(
            turso_write_error_kind(&turso::Error::Error("write conflict".to_string())),
            "conflict"
        );
        assert_eq!(
            turso_write_error_kind(&turso::Error::Constraint("nope".to_string())),
            "other"
        );
    }

    #[tokio::test]
    async fn read_connection_uses_query_only_mode() {
        let db = AimemDb::memory().await.expect("memory db should open");
        let err = db
            .read_conn()
            .expect("read connection should exist")
            .execute(
                "INSERT INTO aimem_meta (key, value) VALUES (?1, ?2)",
                ["forbidden", "1"],
            )
            .await
            .expect_err("query-only connection must reject writes");
        let msg = err.to_string().to_ascii_lowercase();
        assert!(
            matches!(&err, turso::Error::Readonly(_))
                || msg.contains("readonly")
                || msg.contains("query_only"),
            "expected readonly/query_only error, got {err:?}"
        );
    }

    #[tokio::test]
    async fn fetch_drawers_applies_all_filter_combinations_and_limit() -> DbResult<()> {
        let db = AimemDb::memory().await?;
        for (id, wing, room, filed_at) in [
            ("first", "one", "shared", "2024-01-01T00:00:00Z"),
            ("middle", "one", "other", "2024-01-02T00:00:00Z"),
            ("last", "two", "shared", "2024-01-03T00:00:00Z"),
        ] {
            let drawer =
                crate::types::Drawer::new(id, wing, room, "text", "tester").with_filed_at(filed_at);
            db.insert_drawer(&drawer, None).await?;
        }

        let cases: [(Option<&str>, Option<&str>, &[&str]); 4] = [
            (Some("one"), Some("shared"), &["first"]),
            (Some("one"), None, &["middle", "first"]),
            (None, Some("shared"), &["last", "first"]),
            (None, None, &["last", "middle"]),
        ];
        for (wing, room, expected) in cases {
            let drawers = db.fetch_drawers(wing, room, 2).await?;
            let ids: Vec<_> = drawers.iter().map(|drawer| drawer.id.as_str()).collect();
            assert_eq!(ids, expected, "wing={wing:?}, room={room:?}");
        }
        Ok(())
    }

    #[tokio::test]
    #[cfg(all(unix, target_pointer_width = "64"))]
    async fn file_database_uses_turso_multiprocess_wal_sidecar() {
        let temp_dir = tempfile::tempdir().expect("temp dir should create");
        let db_path = temp_dir.path().join("nested/aimem.db");

        let db = AimemDb::open(&db_path)
            .await
            .expect("file db should open with multiprocess WAL");

        assert!(
            db_path.with_extension("db-tshm").exists(),
            "file-backed AimemDb should create Turso .tshm sidecar for multiprocess WAL"
        );

        drop(db);
    }
}
